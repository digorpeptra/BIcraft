# Threat model

Status: first version, 2026-12-02. This page says what BIcraft protects, from whom, how, and
what it leaves to others. It summarizes; each row links to the note or code that holds the
detail. How to report a problem is [SECURITY.md](../../SECURITY.md).

Every claim below was checked against the code or the linked note on the date of its revision
(see "Revision history"). A claim that becomes false is a documentation bug: fix the page with
the change that made it false.

## Assets

| Asset | Where it lives | Why it matters |
|---|---|---|
| The user's files and data | PBIX, PBIT, PBIP, TMDL, TMSL and data files on disk or in a server workspace; table data in memory and in spill files | client data, unsaved work |
| Credentials and tokens | data-source passwords, keys and bearer tokens (session memory); remembered sign-ins (Windows Credential Manager, or owner-only files on Linux); the server's API-token hashes, OIDC settings, viewer login cookies; the control channel's per-launch token | access to databases, web sources and the BIcraft server itself |
| Other users' sessions and data on a server | each workspace's session, its document views, readers' copies, recovery journals | confidentiality and integrity between users and workspaces |
| The machine | the desktop user's account; the server's host or pod | code execution, file access outside the work, resource exhaustion |

## Adversaries and what BIcraft does

### A hostile file

**Who.** Anyone who hands the user a file: a PBIX or PBIT, a PBIP folder, an ABF backup,
VertiPaq parts, an XPress9 stream, an SQLite metadata database, a ZIP, a `.pbiviz`, a VPAX, a
Power Query template.

**What BIcraft does.**

- Input files are hostile by rule ([AGENTS.md](../../AGENTS.md) §3): no `unwrap`, `expect`, `panic!`,
  `unreachable!`, `todo!` or `unimplemented!` in non-test code, denied by clippy lints at each
  crate root; indexing through `get()`;
  `unsafe_code = "forbid"` across the workspace; checked arithmetic; allocations sized from input
  capped; recursion bounded.
- Every reader is fuzzed: cargo-fuzz targets under `fuzz/` (each a `[[bin]]` of
  `fuzz/Cargo.toml`) and a stable-Rust smoke test per
  reader crate (`crates/*/tests/fuzz_smoke.rs`) that runs in every `cargo xtask ci`
  ([fuzzing.md](fuzzing.md) lists the targets and the findings fixed).
- ZIP: `bicraft_opc::for_each_zip_entry` refuses encrypted entries, links, special files and
  names that leave the folder, and stops ZIP bombs early (entry count, per-entry and total
  decompressed size, expansion ratio; [formats/pbiviz.md](../formats/pbiviz.md) gives the
  `.pbiviz` caps).
- Decompressors cap their output (XPress9, XPress8), parsers cap nesting (M and DAX parsing,
  JSON in M: `bicraft_data::Limits`).
- A command never panics on any parameters and any session state (`crates/engine/tests/hostile_params.rs`),
  and `Session::execute` runs every command under `catch_unwind` as a safety net: a crash in one
  command becomes an error, the session stays.
- A PBIP project cannot point BIcraft at files outside its folder: `bicraft_pbip::locate` only
  picks child folders and does not follow `datasetReference.byPath`
  ([server-mode.md](../server/server-mode.md), "Projects").
- R and Python visuals never run (drawn as placeholders). A Power Query script (`Python.Execute`,
  `R.Execute`) runs in the user's own interpreter only when the caller names its family in
  `allow_connectors` (nothing names it for them), never in server mode; it runs with the user's
  rights, as in Desktop ([formats/scripts.md](../formats/scripts.md)).
- A custom visual's JavaScript never runs (below).

**What it does not do.** A file can still make BIcraft work hard within the caps (large but
legal models); the caps are sized for a desktop machine, and a server sets
`BICRAFT_MEMORY_LIMIT` to bound memory ([beyond-ram.md](beyond-ram.md)). The Power Query
evaluator is covered by caps and safety tests (`crates/data/src/m/tests_safety.rs`) and fuzzed
with M text parsed and evaluated together, with no file access and no connector (the `m_evaluate`
target and its smoke test, `crates/data/tests/fuzz_smoke.rs`).

### A hostile expression (DAX, M)

**Who.** The author of a measure, a query or a file; an agent passing an expression.

**What BIcraft does.**

- DAX is evaluated by BIcraft's own evaluator: no host access, a `timeout_ms` per query (at most
  600 s, `crates/engine/src/dax_query.rs`) and an optional memory budget (`dax.memory`).
- M evaluation is capped by `bicraft_data::Limits`: source size, rows, columns, cell size,
  parsing depth, evaluation depth (unbounded recursion stops at the cap, not the stack), units
  of work and wall-clock time (`crates/data/src/lib.rs`).
- File functions (`File.Contents`, `Folder.Files`) read only under the session's `data_root`;
  without one (the default) they read nothing (`Session::data_root`). The desktop app gives one only when
  the user allows the folder shown (`crates/ui/src/file_access.rs`); it lasts until the report is closed.
- External connectors never run unless the caller names their family in `allow_connectors`
  (`databricks`, `snowflake`, `sqlserver`, `postgresql`, `mysql`, `web`, `odata`, `sharepoint`):
  without it, `Sql.Database`, `Web.Contents` and the others fail as external sources, even under
  `try`. Naming `allow_connectors` is refused to readers and, in server mode, unless the server
  allows the network.
- The data privacy firewall always runs, with the privacy levels the user set; they are kept per
  user, outside the file, so a file cannot choose them. A request that would carry an
  organizational or private source's data to a source it may not reach is not sent, and the data
  of a source with no level goes to no other source until the user sets one. A file's option to
  ignore the levels takes effect only once the user confirms it in the session
  ([formats/data-sources.md](../formats/data-sources.md), "Privacy levels and the firewall").

**What it does not do.** The firewall follows steps, not single values, and has not been
compared with Desktop's (gap G69). Long evaluations are bounded by time and work, not by CPU
quotas.

### A hostile or compromised data source or server

**Who.** A database or web server BIcraft connects to, or someone on the network path.

**What BIcraft does.**

- TLS through rustls with the bundled Mozilla roots (`webpki-roots`) and the authorities the operator
  names (`BICRAFT_CA_FILE`, [auth.md](../server/auth.md#an-organizations-own-authority)); no OpenSSL, no system
  store. Clear-text password methods of MySQL are used over TLS only
  ([formats/mysql.md](../formats/mysql.md)).
- Protocol readers treat answers as hostile and are fuzzed: TDS tokens (`tds_tokens`),
  PostgreSQL messages (`pg_messages`), MySQL packets (`mysql_packets`), OData, Atom and HTML
  payloads (`odata_payloads`), Snowflake SQL API answers and their partitions
  (`snowflake_answers`), Databricks statement answers, chunks and external links' files
  (`databricks_answers`).
- Credentials go only where they belong: a web credential is used for URLs under the prefix it
  was stored for, and a redirect never carries a credential to a URL it does not cover; the OAuth
  sign-in client sends no proxy, follows no redirect and caps answers ([sign-in.md](sign-in.md)).
- BIcraft never forwards a caller's token to a data source ([auth.md](../server/auth.md)).

**What it does not do.** A source BIcraft connects to sees the queries and credentials meant
for it; a compromised source can return wrong data. Kerberos is not offered for SQL Server
(NTLM only). The connectors have been tested against local test servers and, for some, one real
server; see the gaps of each connector.

### A hostile custom visual (`.pbiviz`)

**What BIcraft does.** BIcraft never runs a custom visual's JavaScript, in the app, the viewer
or the renderer: an embedded visual is drawn as a labelled placeholder with its package's icon
([formats/pbiviz.md](../formats/pbiviz.md), [render.md](render.md)). `visual.import_custom` reads a
`.pbiviz` as hostile input (caps, allowed paths, a GUID that cannot leave `CustomVisuals/`), and
the `pbiviz_read` fuzz target covers it. BIcraft's own visuals are drawn by its Rust renderer;
their TypeScript runs only in Power BI, with `privileges: []` (no web access, no download)
([community-visuals.md](community-visuals.md), "Runtime"). Images and SVG the viewer serves carry
a sandboxing `Content-Security-Policy` and `nosniff` (`crates/view/src/lib.rs`).

**What it does not do.** BIcraft does not sandbox visuals in Power BI: a visual embedded in a
file BIcraft writes runs there under Power BI's own rules.

### A malicious MCP or CLI caller

**Local (`bicraft-cli`, `bicraft-cli mcp` on stdio).** These run with the user's own rights on
the files the caller names: an agent driving them can read and write what the user can. That is
by design and out of scope ([SECURITY.md](../../SECURITY.md), "Scope"): run the agent under an
account, container or folder that limits what it may touch. They launch no process except the
OS handler of `file.open_in_desktop` (the session's own saved file, never a caller's path, no
shell), and open network connections only for the connectors named in `allow_connectors` and
for the OAuth sign-in.

**Confined (`bicraft-cli serve --root DIR`).** Each workspace's session runs in server mode
([server-mode.md](../server/server-mode.md)):

- every path parameter of every command is resolved under the workspace folder: absolute paths,
  drive letters, `..`, UNC and device paths, NUL, alternate data streams and reserved names are
  refused, and links or junctions that leave the root are refused after canonicalization;
- uploads create plain files only; a zipped project is extracted without links, special entries
  or zip-slip names;
- commands that launch a process (`file.open_in_desktop`) or hold credentials for everyone
  (`source.credentials`, `source.sign_in`, `source.sign_out`), and the proxy's setting (`source.proxy`), are denied; connectors need
  `--allow-network`;
- with the network allowed, an editor's query still connects neither to the machine that serves
  (its loopback, its own addresses) nor to its link or its cloud's metadata service, whatever name,
  redirect or protocol leads there: those would take it for the server. The rule is checked on the
  addresses a name resolved to, and only they are connected to; the operator names the exceptions
  (`--connect-near IP:PORT`; [server-mode.md](../server/server-mode.md#where-the-connectors-connect-2026-12-23)). A proxy is
  asked for the address that was checked, not for the name ([proxy.md](proxy.md#on-a-server));
- no answer names a server folder (`crates/mcp/src/http/paths.rs`);
- request bodies, uploads, connections (per server and per address), views and concurrent reads
  are capped ([web-deployment.md](../server/web-deployment.md), "Flags"), and so are the memory, a query's time
  and a batch's steps ([server-mode.md](../server/server-mode.md), "Caps").

**What it does not do.** A check and its use are separate system calls: a process that can
change the workspace between them can escape, so BIcraft must be the only writer of a workspace
volume (residual risks in [server-mode.md](../server/server-mode.md)). Hard links cannot be told apart
from files. A company's own network is where its databases are, so BIcraft does not refuse private
addresses: with `--allow-network`, an editor's query reaches what the server reaches there, which a
`NetworkPolicy` or a firewall narrows to the sources meant.

### Other users of server mode

**What BIcraft does.**

- Authentication of every request before any workspace lookup: OIDC JWTs (signature, `iss`,
  `aud`, `exp`; `alg: none` refused; HMAC only when configured), a trusted identity header
  accepted only from the proxy's TCP address, or API tokens stored as SHA-256 and compared in
  constant time ([auth.md](../server/auth.md)). Without any mode, `serve` listens on loopback only.
- A workspace ACL with `editor` and `reader` grants; a closed workspace answers 404 like a missing
  one. Each command declares its effect, `Mutating` by default, so a new command is never
  readable by accident; a test lists every command's class.
- **Who may do what** is one table, and a test asks every route as every caller and every command as
  every reader (`crates/mcp/tests/http_viewer/table.rs`):

  | Caller | MCP commands | Files | The viewer | Embed tokens, every login |
  |---|---|---|---|---|
  | no credential, or a wrong one | no (401) | no | the embed page's own files only | no |
  | a workspace's caller, on another workspace | no (404, as a missing one) | no | no | no |
  | a frame (embed token) | no | no | its one file, no export unless the token allows it, no other report | no |
  | a reader | the read-only ones about the open file | download | saved files, exports within the report's setting | no |
  | a reader under model roles | the six that read data through the roles | no | the same, through the roles, a file with its own data only | no |
  | an editor | every one server mode allows | download, upload, delete | their session, the control channel | no |
  | an owner | as an editor | as an editor | as an editor | yes |
  | a browser login (cookie) | no | download only | as its identity | the owner's, from its own page |

- Readers read saved files, never an editor's unsaved edits, the DAX query and TMDL script tabs
  included; they are told nothing of what the session's editors do, and stop no query but their own;
  each document view is private to the identity that opened it; exports from the viewer are kept in
  memory and offered to that view only ([server-mode.md](../server/server-mode.md), "Exports from the viewer").
- A right that ends is felt by what is already open: every request is authenticated and checked
  against the ACL again, and an open event stream looks every second at the login or the API token
  that opened it ([auth.md](../server/auth.md), "What an ended right closes").
- What a server shares between identities (login links, logins, page views, exports waiting to be
  fetched, revoked embed tokens) has a share for each identity or workspace, so one of them cannot take
  it all; an upload waits for its own workspace's tool call, not for another's.
- A provider's logout (`POST /oidc/backchannel-logout`, off unless an issuer lists its clients) is
  asked without a credential: only a token the issuer signed for a listed client ends anything, a
  refused one counts as a failed sign-in, and it can only take rights away
  ([auth.md](../server/auth.md#the-viewer-in-a-browser)).
- The browser viewer: `Host` allow-list, a one-time login URL, an `HttpOnly` cookie bound to one
  workspace and identity and re-checked against the ACL, CSRF checks (`X-Bicraft-Token`,
  `Origin`, `Sec-Fetch-Site`) on every `POST`; the cookie never reaches the MCP endpoint or the
  upload and delete routes.
- Framing: every page sends `frame-ancestors 'none'` except the embed page, which only the
  operator's `--embed-origin` origins may frame. Embed tokens are HMAC-signed with the server's
  secret, short-lived, for one file of one workspace with reader access, and reach that view's
  API only, never the MCP endpoint or the file routes; the embed page uses no cookie
  ([embedding.md](../server/embedding.md)). A frame exports nothing unless its signed token allows the page
  (PDF) or a visual's data; the server refuses every other export from it, whatever the page asks,
  and what it does export is made under the token's roles. Issuing, listing and revoking tokens need the owner role, checked
  by the server on every request. From the app's owner screen they are signed by the session
  cookie, the id of the owner's own view, its CSRF token and the same origin, so another site
  cannot use an owner's cookie to mint a token; without a view the cookie is not accepted on them
  at all. The list holds no token, user name or custom data, is bounded, and is written only to the
  operator's `--viewer-logins-dir`. When a
  token or a reader's sign-in ends, the page drops the
  report's data and says so; it is the server that refuses, the page only stops showing.
- A reader's model roles, user name and `CUSTOMDATA()` text come from the operator's grants or a
  signed embed token, never from the reader; results are kept per whole set of them, and two grants
  that give one reader different texts refuse them ([auth.md](../server/auth.md), "Model roles").
- Behind the workspace controller, model roles travel from its gateway to the workspace's pod, each
  way around them closed ([kubernetes.md](../server/kubernetes.md#the-gateway)):

  | Attack or accident | What stops it |
  |---|---|
  | a client sends the scope header itself, once, repeated or in another case, to gain or drop roles | the gateway removes every copy and writes its own; the pod refuses a repeated header (400) |
  | another pod, or the pod's own network, sends the pod a scope | `NetworkPolicy` admits the controller only, and the pod takes identity and scope from the gateway's address only (400) |
  | the same, with two controllers (`controller.replicas`) | the pod then trusts a range of addresses, the cluster's pods as a rule, so `NetworkPolicy` alone keeps the others out: enforce it (a network plugin that does), or stay with one controller |
  | the header is lost, cut, malformed or too long on the way | a reader without a scope is closed out (404), anything that does not read back whole is a 400; "no roles" is an explicit empty list |
  | a scope meant for another workspace, or given with editor access | the scope names its workspace; either is closed (404) |
  | a pod too old to apply roles, during a rollout or with a pinned image | the gateway asks `/readyz` before each such request and refuses (503); the reader is in no access group, so an old pod that is reached anyway has no grant for them (404) |
  | a grant changes while the access and the roles are computed | both come from one copy of the grants |
  | a view opened with other roles, or as an editor, is used again | roles hold per request and kept results are keyed by roles, user and custom data; an editor's document view is refused to a reader (403) |
- Two workspaces never share a session or a folder; the Kubernetes packaging runs non-root with a
  read-only root file system, all capabilities dropped and `NetworkPolicy` objects
  ([kubernetes.md](../server/kubernetes.md)).

- Each attack tried on a server is listed with its test: [server-attacks.md](server-attacks.md).

**What it does not do.** No row-level security for a reader whose grants name no model roles (View
as is their own choice). Rate limits are off unless the operator sets them (`--rate-limit`,
[auth.md](../server/auth.md), "Rate limits"), and limits and quotas are each process's own: replicas do not
share them. A workspace takes the disk there is unless the operator sets `--workspace-quota`. What an identity provider or a proxy takes back is felt
at the next request; a browser login made through one lasts until it expires or an owner ends it
([auth.md](../server/auth.md), "The viewer in a browser").

### Other local programs

**What BIcraft does.** The desktop control channel and the viewer's control relay are off by
default. When on, the control channel listens on `127.0.0.1` only, needs a random 128-bit token
made at each launch and compared in constant time, closes the connection on a wrong token (with a
growing delay), refuses HTTP request lines so a web page cannot reach it, and caps connections,
rates, queues and line length ([desktop.md](desktop.md), "Control channel"). The token file is
owner-only: mode `0600` on Unix; on Windows an access list with one entry for the user, set
before the token is written and checked after (`bicraft_http::write_owner_only`). The local
viewer (`bicraft-cli view`, `mcp --view`) listens on loopback and checks `Host`, a per-run token,
`Origin` and `Sec-Fetch-Site` on its `POST` routes ([mcp.md](../agents/mcp.md), "Live viewer").

Remembered sign-ins are kept in the Windows Credential Manager, or on Linux in owner-only files
(folder `0700`, files `0600`) named by a hash, so no server name shows. Data-source passwords and
keys given with `source.credentials` stay in the session's memory only; tokens and secrets have a
`Debug` that hides them and never reach answers, logs or the recovery journal
([sign-in.md](sign-in.md)).

**What it does not do.** Another program running as the same user can read the token file, the
Linux sign-in files (not encrypted) and the Credential Manager, and can read BIcraft's memory: an
account's own processes are trusted.

### The supply chain

**What BIcraft does.** Dependencies come from crates.io only: `deny.toml` refuses any other
registry and any git source, refuses wildcard versions, allows only the permissive licences it
lists (with per-crate exceptions for bundled fonts) and fails on RustSec vulnerabilities, with no
advisory ignored today. `cargo xtask deny` runs it. The gate's builds use `Cargo.lock`
(`--locked`), the container build is checked to use `--locked` (`cargo xtask deploy check`), and
release archives ship with `SHA256SUMS` ([releasing.md](releasing.md)). Third-party code and
assets are listed in [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) and
[ATTRIBUTION.md](../../ATTRIBUTION.md).

**What it does not do.** No code signing of the binaries (Windows SmartScreen may warn), no
signed container image or image scanning yet ([kubernetes.md](../server/kubernetes.md), "Not done
yet"). `cargo xtask sbom` writes a CycloneDX bill of materials of the binaries' crates
([ci.md](ci.md#assets-and-dependencies)), not yet attached to releases. `cargo deny` runs only where it is installed; with GitHub Actions off, the maintainers run
it locally.

## Out of scope and known limits

- **No sandbox around the process.** BIcraft's own checks (caps, server mode, `allow_connectors`)
  are the boundary; it does not drop privileges, use seccomp or AppContainer itself. Isolation of
  the whole process is the operator's (a container, a service account).
- **Secrets are held in memory** for the session's life (credentials, access tokens, refresh
  tokens); they are not wiped from memory after use and can reach swap or a crash dump.
- **The web deployment's own hardening** (TLS termination at the ingress, or the certificate and
  key files and their renewal when `bicraft-cli serve --tls-cert` terminates it, the ingress, rate limits, network
  isolation between tenants, the image registry, backups of workspace volumes) is the operator's;
  BIcraft ships a chart and manifests that set safe defaults but does not enforce them.
- **Unsigned binaries** on every platform, macOS archives included (no Apple developer account yet).
- **Power BI Desktop and Microsoft's services** are not covered: report their problems to
  Microsoft. What a file BIcraft writes does when opened there is Power BI's behaviour.
- **The local user's own actions**: the CLI and stdio MCP server do what their user (or the agent
  the user runs) asks, with that user's rights.

## Revision history

| Date | Change |
|---|---|
| 2026-12-24 | A call has a time and a workspace can have a quota of disk ([server-mode.md](../server/server-mode.md#caps-2026-12-11), G568). |
| 2026-12-24 | The attacks on a server, each with its test ([server-attacks.md](server-attacks.md), G568); what evaluations allocate counts against a server's memory limit. |
| 2026-12-23 | The browser app's page may frame a `blob:` document, which only its own script can make: the PDF Print prints, blocked until then (`frame-src blob:`). Every route an embed token reaches is listed and tested (G162). |
| 2026-12-23 | Second review of the server ([web-deployment.md](../server/web-deployment.md#security-review-2026-12-23), G436): the table of who may do what and its test; connectors kept off the machine that serves; readers are not told of the session's other callers nor of unsaved query tabs; frames keep to their file; open streams end with their login or token; shares of what a server's callers have in common. Claims that had become false (no owner level, no logout, no batch cap, no memory limit) are gone. |
| 2026-12-23 | What a reader or a frame is sent is what they may read: no query text under model roles, no text of the model in a frame, nothing of other callers' activity, no condition of a hidden filter. What a reader leaves in a report is kept per identity and roles (G41, G162). |
| 2026-12-23 | Two controllers: the range of addresses a workspace pod then trusts, and the rights on one `Lease`; read replicas carry no editor grant, no embed secret and a read-only mount (G432). |
| 2026-12-23 | Behind the workspace controller, the embed page wakes no workspace for a caller without a token and says nothing of which exist while they sleep; a reader is not told a workspace's other readers, their model roles or custom data; replicas with one private folder share the revoked embed tokens (G162). |
| 2026-12-02 | First version: assets, eight adversaries, out of scope; claims checked against `main` at bf47078e. |
| 2026-12-02 | The M evaluator and the Snowflake and Databricks answer readers are fuzzed (`m_evaluate`, `snowflake_answers`, `databricks_answers`; gap G134 closed). |
| 2026-12-02 | Privacy levels are kept per user, not in the file; a source with no level blocks combining; a file's option to ignore the levels needs the user's confirmation. |
| 2026-12-16 | Embedding a report in another site (G162): framing allowed per origin on the embed page only, signed short-lived embed tokens reaching one view's API. |
| 2026-12-22 | Embed tokens made, listed and revoked from the app (G162): the three owner routes accept the viewer's cookie with the view's CSRF token; a bounded in-memory list without secrets. |
| 2026-12-22 | A frame's exports (PDF, a visual's data) are off unless the embed token allows them; before, a frame's view answered every export a reader may ask for, a whole-file Convert included when its token had no role. |
| 2026-12-21 | A frame or a reader's viewer whose access ended drops the report's data; an embed view's event stream ends with its token; `CUSTOMDATA()` from grants and embed tokens; the report in words for screen readers, written as text only (G162). |
| 2026-12-22 | Model roles through the workspace controller's gateway: the scope header, its checks and the refusal of older pods; an editor's document view closed to its caller once a reader (G162). |
