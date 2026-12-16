# Embedding a report in another site

Status: implemented 2026-12-16 (G162; code `crates/auth/src/embed.rs`, `crates/mcp/src/http/viewer.rs`,
`crates/ui/src/reading.rs`, `apps/bicraft-web/src/web.rs`). Sources: BIcraft's own design; the
framing rule is the `frame-ancestors` directive of Content Security Policy Level 2, the token is an
HMAC-SHA-256 over BIcraft's own payload.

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
the person who issues tokens is an owner of the workspace (docs/auth.md, "Roles").

An origin is `https://host[:port]` (or `http://` for a test on one machine): a scheme, a host and
an optional port, nothing else. A path, a query, a user name, `*` or a wildcard host is refused at
start with the reason. The startup log says how many origins may frame the embed page and whether
embed tokens are on; it never shows the secret.

The secret is at least 32 bytes, read once at start (trailing whitespace dropped). Make one with

```sh
bicraft-cli serve token embed-secret > embed.secret   # 64 hex digits; keep the file owner-only
bicraft-cli serve --root /srv/ws --api-tokens tokens.json --grant token:portal=sales \
  --embed-origin https://intranet.example.com --embed-secret-file embed.secret
```

On Kubernetes, put the secret in a Secret and name it in `viewer.embed.existingSecret`; the chart
mounts it read-only and sets `BICRAFT_EMBED_SECRET_FILE` (the secret is never in the
environment).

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

An embed token names one workspace, one file in it, the reader access, its expiry, and
optionally the model roles and the user name the report is filtered with. It is issued by the
site's back end, never in the browser of the person who looks at the report.

Over HTTP, by an owner of the workspace (an editor or a reader gets 403; without embed tokens on,
404):

```http
POST /w/sales/view/embed-token
Authorization: Bearer <an owner's API token or OIDC access token>
Content-Type: application/json

{"file": "reports/sales.pbip", "ttl_secs": 900, "model_roles": ["East"], "user": "ana@example.com"}
```

```json
{"token": "bce_…", "expires_at": 1797400000, "expires_in": 900}
```

Or from the command line, with the secret file (no server needed):

```sh
bicraft-cli serve token embed --secret-file embed.secret --workspace sales \
  --file reports/sales.pbip --ttl 900 --role East --user ana@example.com
```

| Field | Meaning |
|---|---|
| `file` | the workspace-relative path of a file the workspace has (checked as a `file.open` path) |
| `ttl_secs` | lifetime, 60 s to 24 h; default 1 h |
| `model_roles` | the model roles applied to everything the report reads (docs/auth.md, "Model roles"); none: the report unfiltered |
| `user` | what `USERPRINCIPALNAME()` and `USERNAME()` return, for row filters written on them; needs at least one role |

The server logs that a token was issued for the workspace, its lifetime and how many roles it
carries; never the token.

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

A `page` the report does not have opens the active page and says so in the status line.

## What a person looking at an embedded report can do

Everything a reader does with a report: slicers, the filters a visual's header offers when the
report shows headers, cross-highlighting and cross-filtering, drill down and up, drillthrough,
tooltips and tooltip pages, the bookmark and page navigators, buttons, and the page tabs when they
are shown. Each frame is a view of its own on the server (selections, slicers and the page are not
shared with anyone).

They cannot edit anything, open another file, list the workspace's files, download the file, run
an engine command, open the MCP endpoint or sign in further. The embed page shows no export or
print button; the token's view still answers the viewer exports a reader may ask for
(docs/server-mode.md, "Exports from the viewer"), under the same roles. The model roles and the
user of the token hold for everything drawn and exported; View as can only narrow them.

## Security model

- **Signature.** A token is `bce_` + base64url(payload) + `.` + base64url(HMAC-SHA-256(secret,
  `bicraft-embed-v1.` + payload)). The signature is checked first, in constant time; nothing of an
  unsigned payload is read.
- **Scope.** A token opens one file of one workspace as a reader. It is refused (401, with
  `WWW-Authenticate: Bearer error="invalid_token"`) when it is malformed, tampered with, signed with
  another secret or expired (60 s of clock leeway), and refused with 403 when it is for another
  workspace, not reader-scoped, or used to ask for another file. The answers say which class of
  refusal it is, never the token, the secret or the payload.
- **Reach.** An embed token is accepted on the embed view's API only (`api/session`, `api/state`,
  `api/events`, `api/interact`, `api/close`, its images and its viewer exports): never on the MCP
  endpoint, the file routes, the viewer's own pages, the login and logout routes or
  `embed-token`.
- **No cookies.** The embed page sets and reads no cookie, so a page of another site cannot use
  the framed page's credentials (no cross-site request forgery through the frame).
- **Expiry and rotation.** A token cannot be renewed: when it expires the frame's requests are
  refused, and the site reloads the frame with a new token. Changing the secret (and restarting)
  invalidates every token issued with the old one at once; there is no list of single tokens to
  revoke.
- **Caps.** An embed frame is a reader's document view, counted against the server's view caps
  like any other (docs/server-mode.md, "Caps"); each token is its own identity for those caps.

## The viewer for readers

A reader who signs in to BIcraft (docs/auth.md, "The viewer in a browser"), and every caller of a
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
- No renewal inside the frame: the framing site reloads the frame before the token expires.
- No list of revoked tokens: rotate the secret to cancel tokens before they expire.
- The embed page has no export or print buttons (its view answers a reader's viewer exports).
