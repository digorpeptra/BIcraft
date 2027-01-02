# Showing a report in another site: how

How to turn it on, ask for a token, write the page around the frame, renew, export and end a token: [show a report in your own site](../server/embedding.md). What this page was before, with the browsers
tried: [the history](../history/embedding.md).

| Part | Where |
|---|---|
| the token: its payload, its signature, its checks | `crates/auth/src/embed.rs` |
| the routes, and the lists of tokens issued and revoked | `crates/mcp/src/http/viewer.rs`, `embedlists.rs` |
| the frame and the reader's window | `crates/ui/src/reading.rs`, `apps/bicraft-web/src/protocol.rs`, `web.rs` |
| the owner's screen | `crates/ui/src/embed_tokens.rs` |

The framing rule is the `frame-ancestors` directive of Content Security Policy Level 2; the renewal message uses the HTML standard's `window.postMessage`.

## Turning it on

| Setting | Flag | Environment | Auth config file | Helm (`deploy/helm/bicraft`) |
|---|---|---|---|---|
| Origins allowed to frame the embed page | `--embed-origin ORIGIN` (repeatable) | `BICRAFT_EMBED_ORIGINS` (comma-separated) | `"embed_origins": [...]` | `viewer.embed.origins` |
| Secret embed tokens are signed with | `--embed-secret-file FILE` | `BICRAFT_EMBED_SECRET_FILE` | `"embed_secret_file": "..."` (relative to the file) | `viewer.embed.existingSecret` + `key` (mounted as a file) |

Both need an authentication mode: who issues tokens is an owner of the workspace. An origin is a scheme, a host and an optional port (`http://` for a test on one machine); a path, a query, a user name,
`*` or a wildcard host is refused at start with the reason. The secret is at least 32 bytes, read once at start, its trailing whitespace dropped. The startup log says how many origins may frame the page
and whether tokens are on, never the secret.

On Kubernetes the chart mounts the secret read-only and names its file in `BICRAFT_EMBED_SECRET_FILE`: it is never in the environment.

With the workspace controller (`deploy/helm/bicraft-controller`) the same
settings are `workspaces.pod.embed.origins`, `.existingSecret` and `.key`: every workspace pod gets
the origins and the secret, and the controller gets the secret too, because its gateway sits in
front of the pods. The gateway forwards the embed page `/w/<id>/view/embed/` and its files to a
running workspace without credentials. Asking for the page wakes nothing: a workspace that sleeps is
answered with a page that says the report is opening, asks with the frame's token (which wakes the
workspace once the gateway has checked it) and loads again (`crates/controller/src/waiting.rs`, [kubernetes.md](kubernetes.md)). A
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

The embed page itself holds no data and needs no credentials: it is the browser app, which reads
its token and asks for the report with it. It answers the same for every well-formed workspace id,
so it says nothing about which workspaces exist.

## Issuing a token

By an owner: from the app ([the owner's screen](#the-owners-screen)), over HTTP (`POST /w/<id>/view/embed-token`; 403 for an editor or a reader, 404 when tokens are off), or with
`bicraft-cli serve token embed` and the secret's file, without a server. The [fields](../server/embedding.md#ask-for-a-token) are checked: `file` as a `file.open` path; `ttl_secs` from 60 s to 24 h;
`user` and `custom_data` (1 to 1024 characters, no control character) only with a role; `lang` a language tag, one without phrases being said in the answer's `note`. A token over 8 KiB is not issued.

`user` is what `USERPRINCIPALNAME()` and `USERNAME()` return, `custom_data` what `CUSTOMDATA()` does. `id` is 128 random bits in hex, by which an owner revokes the token; it is no credential.

The server logs that a token was issued, its workspace, its lifetime and how many roles it carries, never the token. The command line prints the token on stdout, its id and its expiry on stderr.

## Revoking a token

`POST /w/<id>/view/embed-revoke` takes `{"id"}` or `{"token"}` and answers `{"revoked": true, "id", "until"}`, or `{"revoked": false, "reason": "expired"}` when there is nothing to do. From then on the
token gets 401 and `embed token revoked` (with `WWW-Authenticate: Bearer error="invalid_token"`), and the views it opened close at once.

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
why. The browser logins in the folder are shared too ([auth.md](auth.md#the-viewer-in-a-browser)). Without
a shared folder each process keeps its own list, and rotating the secret is the way to cancel tokens
early. The bicraft chart mounts such a folder for one pod or for several (`viewer.logins.enabled`, with a
`ReadWriteMany` claim above one), the controller's for a workspace's own pod (`workspaces.pod.viewerLogins`).

## Renewal in the frame

The site [posts a new token](../server/embedding.md#keep-it-open-a-complete-page) to the frame, `{type: "bicraft-embed-token", token}`.

The app takes it only when the message comes from the frame's parent page, from one of the
origins the server allows to frame the embed page (`--embed-origin`, exactly, scheme and port
included), and when the new token names the same workspace and the same file as the one it holds;
it then sends it on its next requests, and the event stream takes it when it reconnects. It
answers the parent page, at that origin only, with `{type: "bicraft-embed-token-result", accepted, reason?}`.

A message from any other origin is refused without an answer; messages of other types are
ignored. The server checks every token as before: the app only makes sure a new token opens the
same report, and the server lets a token of the same scope (workspace, file, roles, user, custom data) take
over the frame's view, which only that frame knows the id of. A token for another reader (other roles, user, custom data or exports) is taken too: what the first reader saw leaves the frame at once, and
the report opens for the other one on the page shown, without the first one's slicers. A revoked token stays revoked: the new one has its own id.

The complete page of the guide is run word for word by `apps/bicraft-cli/tests/browser_control/embedding.rs`.

## When access ends

When the token is revoked, or expires without a renewal, the frame stops asking the server, drops
the report it held (its data, its drawing, its images) and says that access has ended, in the reader's language and through a live region for screen readers.
The server ends a frame's event stream when its token expires,
so an idle frame says so too, within the second or so its reconnection takes. A token the
embedding page posts afterwards ("Renewal in the frame") brings the report back: on the frame's own
view when only the token had expired, on a new one after a revocation, which closed it, opened on
the page shown before. A server that cannot be reached, is restarting or is busy is another matter:
the frame keeps its last drawing under an error line and tries again. When the server comes back
without the frame's view (a restart, a workspace that slept, another replica), or had no room to open
one (its caps on open views, its memory), the frame opens a view by itself with its token, on the page
it showed; with what its reader had picked: the frame
does their actions again in the new view, in order (200 at most; a reader who did more finds the report as it was saved).

A signed-in reader's viewer (the browser app and the HTML page) says the same when their sign-in
ends or the workspace is closed to them. An editor's window stays, with its unsaved input, under
an error that asks to sign in again.

## The frame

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
| `play`, `pages` | the pages turn by themselves: `play=20s` ([server-mode.md](server-mode.md#a-report-on-a-wall-screen)) | off |

**Keyboard.** Tab enters the frame from the page around it and goes through the report: the export
buttons when there are any, the page, each visual, then the page tabs, and out of the frame on the
other side; Shift+Tab goes back the same way (`crates/ui/src/keyboard.rs`). Ctrl+Right enters the focused visual's data points or a slicer's items, the
arrows move among them, Space or Enter picks one, Escape comes back.

A `page` the report does not have opens the active page and says so in the status line.

## The owner's screen

An owner connected to a server, from the desktop app or the browser, has an **Embed** button in the status bar while a saved report is open and tokens are on. A token is shown once, and kept by the open
dialog alone. The list holds the tokens issued by this server process, and by the replicas that share its folder, that still hold.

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

## Export and print

| `export` | The frame offers | The server answers |
|---|---|---|
| `pdf` | **Export to PDF** and **Print**, for the page shown, all the pages or a range (`1-3, 5`, counted as the page tabs are) | `export_pdf`, `print` |
| `data` | a visual's **Export data**, as the report's own setting allows | `export_data` |

The file holds only what the frame's reader sees: it is made under the token's model roles, user
and custom data and the view's own slicers, selections and View as. Without the permission the
server refuses the request (403, `this embed token does not allow this export`) whatever the page
shows. A frame never gets the other viewer exports (a PNG of a page, the model's documentation,
Convert, Redact a copy). A PDF asked for with a token that does not allow `data` leaves out the tables of its
charts' values that screen readers are given ([render.md](render.md#pdf-and-printing)). The permissions are signed in the token and are part of its scope: a
token with others opens a view of its own. A permission holds until the token expires or is
revoked.

The frame says beside the buttons, and to a screen reader, what became of the file.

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
  | `POST api/interact?v=` (the view's token too) | the page, slicers, filters of unlocked cards, selection, drill, sort, tooltip, bookmarks, focus, a visual's rows and records, View as
(narrower only); an export only as the token allows, else 403 |
  | `GET api/download/<id>?v=` (the view's token too) | the file an allowed export just made |
  | `GET api/first?v=&w=&h=&d=` | the page drawn for a phone that opens it, then that view's snapshot ([interface.md](browser-app.md#the-first-page-on-a-phone)) |
  | `GET api/contrast/<page>?v=`, `api/drawn/<page>?v=`, `api/asset/<id>?v=` | the page drawn for that view, an image of its snapshot |
  | `GET api/font/…` | glyphs for characters the app lacks; nothing of the report |
  | `POST api/close?v=` (the view's token too) | closes the view |

  A view another token opened is 404 to it, unless that token has the same scope (a renewal). Every
  other route of the viewer answers 403; the MCP endpoint and the files 401; another workspace 403 or
  401. `embed/` and its files need no token and hold no data.
- **No cookies.** The embed page sets and reads no cookie, so a page of another site cannot use
  the framed page's credentials (no cross-site request forgery through the frame).
- **Rotation.** Changing the secret, and restarting, invalidates every token issued with the old one at once.
- **Caps.** An embed frame is a reader's document view, counted against the server's view caps
  like any other ([server-mode.md](server-mode.md#caps)); each token is its own identity for those caps.
- **What the frame is sent.** Its report as drawn, and of the model the names, types and formats the
  drawing needs: no DAX or M text, no role or row filter, no saved query or script, no data source,
  nor the service a thin report's model is on, and nothing another caller of the workspace did.
- **Its one file.** The workspace's other reports are not named to a frame, their drillthrough pages
  included, and it is refused a drillthrough to or from one (403, the same answer whether the file
  exists or not): a page that drills through to another report does not offer it in a frame.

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

- One file a token. The page, slicers and filters of a frame are not kept for a next visit, as a signed-in reader's are ([auth.md](auth.md)): the token names nobody the server knows.
- The owner's screen has not been tried in a browser, nor the dialog Print opens, which a headless browser does not show.
- Tests that can be run again try the whole in Chromium, Firefox and WebKitGTK ([checks.md](checks.md#the-browser-tests)): two readers with their roles on two replicas, a site that is not allowed,
  the keyboard and the accessibility tree, a server without room, a workspace asleep behind the controller's gateway. Safari itself and a screen reader were not tried.
