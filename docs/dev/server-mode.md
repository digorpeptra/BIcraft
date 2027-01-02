# What a session may reach on a server: how

What a caller can never touch, and the limits with their settings: [the page for operators](../server/server-mode.md). How to run the server is in [web-deployment.md](web-deployment.md), who may sign in
in [auth.md](auth.md). What this page was before: [the history](../history/server-mode.md).

| Part | Where |
|---|---|
| the root, the paths, the policy of each command | `crates/engine/src/sandbox.rs` |
| the limits on time and disk | `crates/engine/src/server_limits.rs`, `crates/env/src/deadline.rs`, `quota.rs` |
| where the connectors may connect | `crates/data/src/reach.rs` |
| what no answer tells | `crates/mcp/src/http/paths.rs` |
| the views, their exports, the reader's language, the list of reports | `crates/mcp/src/http/viewer.rs`, `readerlang.rs`, `reports.rs` |

## Local mode and server mode

| | Local mode (default) | Server mode |
|---|---|---|
| How | `Session::new()` | `Session::server(ServerConfig::new(root)?)`, or `Session::from_env()` with `BICRAFT_SERVER_ROOT` set |
| Paths | as given, relative to the process' current directory | relative to the workspace root, checked (below) |
| Commands | all | [six refused](../server/server-mode.md#commands-that-never-run-here), and scripts in Python and R; every connector that uses the network needs the network setting |
| Who uses it | the CLI, `bicraft-cli mcp` (stdio), `bicraft-cli view` | `bicraft-cli serve` (one session per workspace, rooted at the workspace folder) |

The CLI and the stdio MCP server call `Session::new()`: they are in local mode. The mode is fixed when the session is built (`Session::server` / `from_env`); the field is private and
never changes afterwards. A private session a command opens itself (`file.convert`, `project.test {path}`) inherits it.

### Configuration

| Variable | Meaning |
|---|---|
| `BICRAFT_SERVER_ROOT` | turns server mode on: the workspace root, an existing folder. Unset or empty: local mode. A missing folder or a file is an error (`Session::from_env` fails), never a silent local mode. |
| `BICRAFT_SERVER_NETWORK` | `1`/`true`/`yes`/`on` allows network access (the web, database and cloud connectors, DirectQuery included); `0`/`false`/`no`/`off` or unset: refused. Anything else is an error. |
| `BICRAFT_DATABRICKS_EXTERNAL_LINKS` | `1`/`true`/`yes` lets Databricks results over 25 MB come through the workspace's cloud storage: the server then also connects to that storage, by links the workspace gives, without its token. Unset in server mode: no, and such a result fails with a message that says so ([databricks-results.md](../formats/databricks-results.md)) |

Both are read through `bicraft-env` (`ServerConfig::from_env`). `bicraft-cli serve` picks one root
per workspace itself and reads only `BICRAFT_SERVER_NETWORK` (`ServerConfig::network_from_env`),
or `--allow-network`. In code:
`ServerConfig::new(root)?.allow_network(true)`. The root is canonicalized once (symbolic links and
junctions resolved) and kept in plain form (`C:\…`, not `\\?\C:\…`) for joining and messages.

## Path rules

Every path parameter (the audit below) goes through `ServerConfig::resolve`:

1. **Lexical checks**, refused with an error naming the class:
   empty; longer than 4096 bytes or 256 components; a NUL byte or another control character; UNC or device paths
   (`\\server\share`, `//server/share`, `\\?\…`, `\\.\…`); a drive letter (`C:…`, also on
   Linux, so a workspace means the same everywhere); an absolute path (`/…`, `\…`); any `..`
   component (refused outright, not normalized away: no ambiguity with links).
   On Windows also: any `:` (alternate data streams such as `x.pbix:s` or `::$DATA`), reserved
   device names in any component and with any extension (`CON`, `PRN`, `AUX`, `NUL`, `CONIN$`,
   `CONOUT$`, `COM0-9`, `LPT0-9`, and the superscript-digit forms), and components ending in a
   dot or a space (Windows strips them, so they alias another name).
   `/` and `\` both separate components on every OS; `.` components and repeated separators are
   dropped.
2. **Canonical check.** The components are walked from the canonical root: each existing entry
   is canonicalized (links and junctions resolved) and must stay under the canonical root. The
   first entry that does not exist ends the walk; the rest is appended as given (save targets).
   An entry that exists but cannot be resolved (a dangling link, no permission, a file used as a
   folder) is refused, so a dangling link cannot be written through to a target created later
   outside the root.
3. The command gets the resolved absolute path in place of the client's value
   (`sandbox::prepare`, called by `Session::execute` before the command runs).

**Projects.** A PBIP project reads and writes many files below the path it is given:

- `file.open` of a project checks the project folder and walks its item folders
  (`.SemanticModel`, `.Report`; at most 200 000 entries, 64 levels): a link whose target leaves
  the root refuses the open. `bicraft_pbip::locate` only picks child folders of the project
  folder (it does not follow `datasetReference.byPath`), so file contents cannot point elsewhere.
- `project.new`, `file.save_as` to a `.pbip` and `file.convert` to a `.pbip` check
  `<dir>/<name>.pbip`, `<name>.SemanticModel` and `<name>.Report` the same way before writing.
- `model.refresh` looks for a `.gitignore` above the project (a warning heuristic) only up to the
  workspace root in server mode.

**`table.import {csv}`** is a file path or CSV text. In server mode a single-line value is
resolved under the root and read when it is an existing file there; a value that plainly names a
file outside (absolute, drive, UNC/device, `..`, NUL) is refused; anything else (`a,b`, or on
Windows `time,12:30`) is CSV text and is never looked up relative to the process' directory.

### Residual risks

- **TOCTOU.** The check and the use are separate system calls. A process that can change the
  workspace between them (replace a folder by a link) can escape. Commands use the resolved path
  right after the check, and the only writer of a workspace volume should be BIcraft itself:
  uploads must create plain files only (never links, never archive extraction that keeps links),
  and no other pod may mount the volume (`ReadWriteOnce`, one PVC per workspace).
- **Links planted later** inside a project (after `file.open`) are not re-checked by `file.save`
  or by sibling files a save touches (`<name>.bak`, `<name>.bicraft-tmp`). Same mitigation.
- **Hard links** cannot be told apart from plain files; a hard link to a file outside the root
  would be read or written. Uploads never create them.
- **Fonts**: `report.render` scans the system font folders unless `system_fonts: false`
  (`BICRAFT_FONT_DIRS` too). They are operator-controlled, read-only and only parsed as fonts.
  The viewer's `GET …/api/font/<languages>/<characters>` sends parts of those fonts to the browser
  app: the request takes code points and language names only, never a file
  ([interface.md](interface.md#characters-the-bundled-faces-lack)).
- **Spill files**, what a large save or refresh has made and not written yet included, go to `BICRAFT_SPILL_DIR` (else the temp folder): operator-controlled.

## Command policy

Each row of the command table (`commands.rs`) carries `server: ServerPolicy`:
`ServerPolicy::ALLOWED`, `ServerPolicy::paths(&[...])`, `ServerPolicy::denied(reason)` or
`ServerPolicy::network(&[...])`. The field is mandatory, so a new command has to decide.
`bicraft_engine::server_policy(id)` reads it, `Session::command_available(id)` says whether a command may run in the session's mode, and
`Session::available_commands(filter)` is `list_commands` without the denied ones. The policy also carries an `effect` (`Effect::Mutating` by default, `ReadOnly`, `Opens`), which decides what a reader may run
([auth.md](auth.md); `Session::reader_check`).

- **Denied** commands are left out of `list_commands` and `tools/list` over HTTP, and fail before running with "`<id>` is not available in server mode: …".
- **Network** commands (`model.refresh`, `model.refresh_schema`) run, and check `ServerConfig::network_allowed` where they would connect. So does any other command that takes `allow_connectors`, and a visual
  over a DirectQuery table.

`only_the_desktop_launch_credentials_and_sign_ins_are_denied_and_only_refresh_uses_the_network` pins which commands are which.

- `report.print` opens the system's PDF application in local mode; on a server it needs `out`, writes the file and opens nothing.
- `Session::desktop_target` answers no path on a server, so the viewer's `POST /api/open-in-desktop` answers 409.
- Power Query reads files under `data_root` only (`bicraft-data`'s own canonical sandbox), and `data_root` is itself a sandboxed path.

### Path parameters

Each is declared in the command's policy as `PathParam::one`, `clearable` (or null, to clear it), `many`, `path_or_text` or `delegated` (resolved by the private session the command opens). The whole list is
`EXPECTED_PATHS` in `crates/engine/src/sandbox_tests.rs`: `every_path_parameter_is_declared_and_audited` compares it with the command table, so a new path parameter fails the test until it is added there.
What the list does not say:

- **A project given as a path** is checked as a tree, in `file.open`, `file.save_as`, `file.convert`, `project.new` and the `reports` of `model.usage`, `model.unused` and `model.document`. Those answers name a
  report by its file name, never by its path.
- **What is found beside a file** must be under the root too: a `bicraft.tests.yaml`, the rule files it names, a `bicraft.env.yaml`.
- **`model.refresh`** writes `.pbi/bicraft-data.bin` inside the open project, and the line of its `.gitignore` when missing. **`model.forget_data`** removes that file; `cache: true`, a user's own folder, is
  refused.
- **`view.interact {report}`**, a drillthrough to another report, is resolved by the action itself, since a viewer's own state reaches it without `Session::execute`. Only that report is read
  (`interact_cross.rs`).
- **`sources.rebase`** takes no path: `from`, `to` and the mappings are text in M. Page files of `report.render` are named from slugs.

## Tests

`crates/engine/src/sandbox_tests.rs`:

- every declared path parameter of every command refuses every class (absolute, drive letter,
  `..`, UNC, device, NUL; on Windows also alternate data streams and reserved names), and
  nothing is written under the root;
- `table.import`/`table.set_data {csv}` and `file.convert {from, to, data_root}` per class;
- accepted relative paths for every path-taking command (files land under the root, results
  name resolved paths);
- link escapes: a folder link, a file through it, a new file through it, a dangling link, a
  project item folder linked outside, a link deep inside a project, writing a project over a
  linked item. Links are made with `symlink` (Unix) or `symlink_dir`, else a junction
  (`mklink /J`, no privilege needed) on Windows; a test prints a note and skips the part it
  cannot set up;
- policy: `file.open_in_desktop` refused (nothing launched, also not with `dry_run`),
  `desktop_target` empty, a connector refused without the network setting;
- configuration parsing; local mode unchanged (no sandbox error for the same inputs).

## In `bicraft-cli serve`

`HttpConfig::session(dir)` (`crates/mcp/src/http.rs`) builds each workspace's session: the workspace folder is the root, so two workspaces cannot reach each other's files. The folder must really be the server
root's direct child, named exactly as the id: a link or junction named like a workspace, or another spelling of an id where the file system ignores case, is answered 404. The stdio server and the CLI keep
local sessions.

Every request is authenticated before the workspace folder is looked up, and a workspace the caller may not open answers 404 like a missing one. Tests: `crates/mcp/tests/http.rs`.

## Files over HTTP

`bicraft-cli serve` exposes each workspace folder at `/w/<id>/files/` ([web-deployment.md](web-deployment.md)). Every path of those routes goes through the same
`ServerConfig::resolve` as tool paths (lexical classes 400, a link leaving the workspace 403), and
the writes keep the residual-risk rules above: uploads create plain files only (`create_new`
temp file in the reserved `.bicraft-tmp/`, then a rename), never links; a zipped project is
extracted by `bicraft_opc::for_each_zip_entry`, which refuses link and special entries, zip-slip
names and ZIP bombs, into a staging folder whose every name is resolved by a `ServerConfig`
rooted there, then moved into place. A link in the last place of a write or a deletion is acted
on itself (a deletion removes the link, an upload replaces it), never followed.

## Paths in answers

Over HTTP no answer names a server folder: tool results, errors and the viewer's snapshots carry paths relative to the workspace. The engine itself reports resolved paths, which is what a
local user wants; the HTTP layer rewrites every string of an answer
(`crates/mcp/src/http/paths.rs`): the workspace folder in each spelling it can take (as given,
canonical, without Windows' verbatim `\?\` prefix, with either separator) followed by a separator
is removed, the folder alone becomes `.`, and the server root is removed the same way where a
message names another place under it (`<workspace>/…`). A folder that only shares a prefix with
the workspace (`demo2` next to `demo`) is left to the root rule. `crates/mcp/tests/http_paths.rs`
runs every engine command (with no parameters and with existing, missing, broken, outside and
output paths), the path-naming tools, the viewer's state and the file routes, and fails on any
answer containing the server's folder.

## Exports from the viewer

`visual.export_data` and `report.export_pdf` take `out` as an option. Without it nothing is written and the answer carries the file (`name`, `media_type`, `data` in base64, at most 64 MB). They are read-only
unless `out`, so a reader may run them without it; with it they write under the root and are an editor's.

The page posts `{action: …}` to `POST …/api/interact?v=<view>`; the server maps it to the command (`bicraft_engine::view_export_request`), runs `Session::view_export_check` for a reader, then
`Session::export_view` under the view's own slicers, selections and View as. The file is kept in memory and offered to that view only, at `GET …/api/download/<id>?v=<view>`: 10 minutes, at most 8 files and
128 MB a workspace, the oldest dropped first. The browser app fetches it with the view's token and saves it as a download (`Request::Export` in `apps/bicraft-web/src/web.rs`).

| Action posted | Runs | File | A reader under model roles |
|---|---|---|---|
| `export_data` | `visual.export_data` | `.xlsx`, `.csv` | allowed: only the rows of the roles, whatever View as |
| `export_pdf`, `print`: `pages` (`"current"`, `"all"`, `"1-3, 5"` or names), `hidden`, `pdf_a`, `high_contrast` | `report.export_pdf` | `.pdf`; Print prints it from a hidden frame, or downloads it | allowed: drawn through the roles |
| `export_png`: `page`, `high_contrast?` | `report.render` of that page | `<page>.png` | allowed: drawn through the roles |
| `document`: `format?`, `include_usage?`, `include_hidden?`, `m_source?` | `model.document` as one file | `model-documentation.md`, `.html`, `.xlsx` | refused |
| `convert`: `format?` `pbix`, `pbit`, `pbip-tmdl`, `pbip-tmsl` | the saved file opened in a private session and saved in the server's temporary folder, read back and removed | `<file>.pbix`, `.pbit`, or `<file>.zip` for a project | refused |
| `redact`: `data?`, `texts?`, `pictures?` | `file.redact` of the saved file, in the same way | `<file>-redacted.pbix`, `.pbit`, `.zip` | refused |

The last three hold the objects, the roles or every row, so none can be reduced to what a reader's model roles show. The file routes refuse such a reader too (403). A reader without model roles may already
download the saved file, so a converted or redacted copy gives nothing more. Answers carry no path, and errors hide the temporary folder. An embed frame gets only what its token allows
([embedding.md](embedding.md#export-and-print)). Save As stays an editor's: it writes the session's model, unsaved edits included, to a workspace file that becomes the open one.

Tests: `crates/mcp/tests/http_viewer.rs`; the one on model roles reads the PDF's text through BIcraft's PDF reader (`bicraft_render::pdf_read`), since the raw bytes show none of the drawn text.

Not there: Desktop's per-visual switch that turns Export data off is not documented in the
public PBIR schemas or `docs/formats/`, so it is neither read nor written (the report-level
`exportDataMode` is).

## Reads under a reader's own view

A reader's view keeps its own slicers, selections, filters and View as. The reads that answer
from that state, a window of a visual's rows past the snapshot's (`visual.rows`: scrolling, a
dropdown slicer's search) and See records (`visual.records`), go through the view too: the
browser app and the desktop app's remote mode send them as `{action: "rows" | "records", …}` to
`POST …/api/interact?v=<view>` (`bicraft_ui::remote::view_read`), never as `run_command` on the
workspace's session, whose state is the editor's. The server runs them under the view's state
(`Session::interact_view`, `crates/engine/src/visual_rows.rs` `rows_in`,
`crates/engine/src/see_records.rs` `records_in`, both under the view's View as) and answers
`{ok, result}` without writing the state back, bumping its sequence or waking the view's event
stream: they change nothing. The whole results kept for the windows (`visual_rows::Wholes`) are
keyed by the filters under the reader's state, and View as and a server's model roles evaluate in
a state of their own, so two readers never share a window. Test
`readers_read_the_rows_of_their_own_view` (`crates/mcp/tests/http_viewer.rs`): two readers with
different slicer selections read different windows of the same table, the editor's state
unchanged.

## Where the connectors connect

An editor's Power Query connects from the server, not from the editor's machine. With
`--allow-network`, a connector therefore does not connect to:

- the machine that serves: loopback, `0.0.0.0/8`, and every address of its own interfaces;
- its link: `169.254.0.0/16`, `fe80::/10`, multicast and broadcast;
- its cloud's metadata service, which hands out the machine's credentials: `169.254.169.254` (in the
  link's range) and the addresses the providers document outside it (`crates/data/src/reach.rs`
  cites each page).

The rule holds for every connector and every protocol (HTTP, the databases' own, the SQL Server Browser's port lookup), for a redirect as for the first request, and for an IPv4 address
written in IPv6. It is checked on the addresses the name resolved to, and only those are connected to, so a name cannot resolve twice to two different places. The refusal says so and names the flag.

**What the operator allows.** A database on the same machine is named with `--connect-near IP:PORT`
(repeatable; an address and a port, not a name), which `bicraft-cli serve` takes together with
`--allow-network`. The rule belongs to the process: it is set when `HttpServer::start` starts a
server with the network allowed (`HttpConfig::connect_near`), and never by the desktop app, the
command line or the MCP server on stdio, whose queries are their own user's.

**What it leaves to the network.** [Private addresses](../server/server-mode.md#the-network-closed), and the machine behind an address that is not its own, such as the Service or the ingress in front of it: a
`NetworkPolicy` or a firewall covers both.

**Through a proxy** the rule holds as well: the proxy is asked for the address the server checked, not for the
name, unless the operator says that the proxy keeps to the rule itself (`--proxy-resolves`; [proxy.md](proxy.md#on-a-server)).

A new connector takes its HTTP client from `bicraft_data::reach::http_agent` and its sockets from
`bicraft_data::wire::tcp`: a test reads the connectors' sources and fails on any other. Tests:
`crates/mcp/tests/http_reach.rs` (over real sockets: the server's own port with a proxy's identity
header, other ports, the link, a redirect, each protocol, and what the operator allows) and
`crates/data/src/reach.rs`.

## Caps

The limits, their defaults, their flags and what happens past each: [the page for operators](../server/server-mode.md#limits-on-time-memory-and-disk). Each refusal names the cap and the flag.

**Where the memory limit comes from** (`bicraft_mem::set_limit`): `--memory-limit`; else `BICRAFT_MEMORY_LIMIT`; else two thirds, but for 256 MiB, of the memory the system gives the process (the cgroup's
`memory.max` in a container, else the machine's); else 4 GiB. `--max-dax-timeout` takes 1 to 600 s. Without `timeout_ms` a query gets the engine's default or the cap, whichever is shorter.

The memory limit covers what callers make the server build, too: what a DAX query or a Power
Query evaluation allocates counts against it as it grows (a query is refused, the server goes on), the
parts of a package held in memory take a quarter of it at most, and the texts of a model and a report
half of it once read; so do those of a `.vpax`, a `.pqt` and a dataflow's JSON. The data model of an Excel workbook takes a quarter. Attacks and tests: [server-attacks.md](../history/server-attacks.md).

The limit counts what is reserved, and what the process holds beyond that past a quarter of the limit. With several askers and large columns the process
itself still passes it for moments: a container needs the limit, half of it and 256 MiB, which the Helm charts give
([What a server holds beyond its limit](memory-and-files.md#what-a-server-holds-beyond-its-limit)). A question refused because others hold the memory waits for its turn and is asked again.
Once nobody has asked for a second, what the questions freed goes back to the system (Linux).

The startup log says the values and where the memory limit came from. The caps live in the
session's `ServerConfig` (`max_dax_timeout_ms`, `max_batch_steps`, `max_time`, `with_quota`; `ServerConfig::dax_timeout_cap`,
`batch_cap`), so a local session (the CLI, stdio MCP) has none. The library's
`HttpConfig::default()` caps DAX at the command's own maximum (600 s); `bicraft-cli serve` always
sets its cap, 120 s unless `--max-dax-timeout` says otherwise. Tests:
`server_caps_on_dax_timeouts_and_batches` (`crates/mcp/tests/http_viewer.rs`, over real sockets) and
`server_caps_and_limits` (`apps/bicraft-cli/src/serve_cmd.rs`: flags, the memory limit's sources and
refusals).

### The time of a call

The clock starts with the outermost command, so the steps of a batch share one call's time. Work is
stopped where it already looked whether its caller had left, between the pages and visuals of a render,
the rules of an analysis, the columns and chunks of a file being written, the steps of a Power Query
evaluation, and inside a connector's wait for its source, the opening of its connection included. Whatever does not look in time is caught at the
end: no file takes its place once the time is over, and an answer that may lack what there was no time
for is not given. A command that had finished its edit keeps it. A call can therefore run somewhat past
its time, by the longest piece of work between two looks.

Power BI's own service stops a refresh after 2 hours on shared capacity ([data refresh](https://learn.microsoft.com/en-us/power-bi/connect-data/refresh-data)), which is the default here. A client that waits for
a plain JSON answer, and any proxy in front, must allow the longest call in silence; one that asks for an event stream gets a keepalive every 15 s.

### The storage of a workspace

What counts is everything in the workspace's folder (uploads in flight, projects, exports, the data a
refresh keeps in `.pbi`, the `.bak` of the last save) and its recovery journals and copies
(`--recovery-dir`); each file and folder for 4 KiB at least, and 200,000 of them fill any quota.

- **From 80 %** the answers to uploads (`warning`) and to commands that write a file (`warnings`) say so,
  and the server's log says it once per workspace, then once more when it is full. `GET …/files/` gives
  `storage: {used, quota}`, and `/metrics`, with `--metrics-workspace-label`,
  `bicraft_workspace_storage_bytes`.
- **When it is full**, uploads (507, before a byte of the body is read; an archive as soon as what it
  holds does not fit), exports, copies, new projects and the rows a refresh would add are refused
  whole, and unsaved edits are no longer copied for recovery. A replacement needs only what it adds.
- **The open file can be saved** past the quota, whole, as long as the rest of the workspace is within it, and
  always when the save adds nothing. So a workspace holds its quota and one open file at most.

Choose a quota below the size of the volume: a file is written beside the one it replaces, so a save
needs the size of the largest file free on the disk itself. Spill files, what a large save or refresh has made and
not written yet, and the temporary copies of a download go to the process's temporary folder (`BICRAFT_SPILL_DIR` names
another for the first two), outside the quota: give that folder a size of its own (the
Helm charts do, `spill.sizeLimit` and the class's `spillSize`).

Code: `crates/env/src/quota.rs`, `crates/env/src/deadline.rs`, `crates/engine/src/server_limits.rs`; tests:
`crates/mcp/tests/http_attack/limits.rs`.

## Read-only servers

`bicraft-cli serve --read-only` (`HttpConfig::read_only`) serves every workspace read-only, so
several processes can serve the same folder at once ([read replicas](kubernetes.md#read-replicas)):

- every caller is served as a reader (`State::served_access`): editors and owners too, and every
  caller of a server without authentication. Their calls take the readers' path ([auth.md](auth.md),
  "Roles"): a private `file.open`, reads from the in-memory read view of the saved file, never a
  session holding edits. The startup log has a line saying so, and the viewer's snapshot says it
  too (`view.role` `reader`, `view.read_only` with the reason, `view.limits.read_only: true`);
  `POST …/view/api/session` answers `"access": "reader"`;
- the browser app shows those callers the viewer, not the editing app (the report, its page tabs
  and the reader's tools; [embedding.md](embedding.md), "The viewer for readers"), and says plainly
  that access has ended when their sign-in does ("When access ends");
- a model edit, a save or any other command a reader may not run is refused before anything runs,
  with a message that starts `this server is read-only (bicraft-cli serve --read-only)`; the file
  routes answer 403 to `PUT`, `POST` and `DELETE` with the same reason;
- nothing is written under the root: no save, upload, deletion or extraction, no removal of an
  earlier run's upload temp folders (`.bicraft-tmp`) at start or at the drain (another process may
  be serving the folder), no recovery journal and no autosave (`--read-only` refuses
  `--recovery-dir`, `BICRAFT_RECOVERY_DIR`, `--allow-autosave` and `--viewer-control`, which needs
  editor access). Viewer logins, and the embed tokens revoked by an owner ([embedding.md](embedding.md),
  "Revoking a token"), and what readers left in their reports ([auth.md](auth.md), "The viewer in a
  browser") stay in memory unless `--viewer-logins-dir` names a folder (outside
  the root, as always);
- the server takes no lock on the workspace's files. Reading them from several processes is safe:
  a read view writes nothing to the saved file; the data of a large `.pbix` stays in it and is read as questions
  need it, and a file changed meanwhile gives an error, never other values. What sessions write besides goes outside the root,
  per process: spill files and export temporaries, removed after use, under the process' temporary folder
  (`TMPDIR`, `BICRAFT_SPILL_DIR`), and, only where a variable names a folder, the kept aggregations and facts of
  columns (`BICRAFT_AGG_CACHE`) and the checksums of files already checked (`BICRAFT_CHECKED_FILES`) (each written
  to a file named after the process id, then renamed into place).

A file changed on disk by someone else (a writable server, a copy) is read again on the next
acquisition: each read view compares the file's fingerprint (paths, sizes, modification times)
with the one it was loaded from ([auth.md](auth.md), "Roles"). Test:
`read_only_servers_share_a_folder_and_write_nothing` (`crates/mcp/tests/http_roles.rs`: two
read-only servers, one with authentication and one without, on one folder answer the same summary,
refuse edits, saves and uploads, and leave every file's size and modification time unchanged, an
upload temp folder included). The Helm chart's `server.readOnly` and `replicaCount`
([kubernetes.md](kubernetes.md), "Read replicas") run such servers as replicas.

## The reader's language

The words BIcraft writes in a report are each reader's. Which language wins: [the page for operators](../server/server-mode.md#the-language-of-a-reader).

- The page says its reader's language on every request, in the header `X-Bicraft-Language`. A client of its own may
  send it too; the embed token's goes before it. A language chosen in the page after an address gave one holds until
  the page is loaded again.
- **The desktop app connected to a server** says the language of its window the same way, so that the words inside the visuals are
  those of the window around them.
- **A tag that is not a language tag** is an error in a token (400 when it is asked for, 401 when a signed one holds it),
  and gives English in an address or in the header. **A language without phrases** (`sv-SE`) gives English words: `--lang`
  says so on stderr, the answer of `embed-token` in `note`, and the snapshot by `ui.fallback`. A browser that names no
  language with phrases leaves the choice to `--lang`.
- **Numbers and dates** stay as the report's culture writes them, in every visual, BIcraft's own included (`ui.numbers:
  "report"` in the snapshot; `render --lang` and `view --lang` write those of BIcraft's own visuals in the language, as
  Power BI gives them its own).
- `USERCULTURE()` is the reader's language, with its usual country when the tag has none (`fr`: `fr-FR`). Only a model or
  a report that calls it has its visuals evaluated again for each language: every other answer is shared.
- The language is in the key of what a view's snapshot is kept under; a page drawn for a view and its exports are made for
  the request that asks, and given to that view only. The language is not in the token's scope: a renewed token may
  change it, and the frame goes on with its page and slicers.
- An agent's call over MCP answers in the session's language (`--lang`, `view.set_language`); its `Accept-Language` decides
  nothing.

Code: `crates/mcp/src/http/readerlang.rs`, `bicraft_engine::reader_language`. Tests: `crates/mcp/tests/http_viewer/language.rs`.

## A report on a wall screen

`?play=20s` on the browser app's address (`/w/<id>/view/app/?play=20s`), or `&play=20s` on the embed page's, turns the
report's pages by themselves in a loop ([interface.md](interface.md#pages-that-turn-by-themselves)).

| Parameter | Values | Default |
|---|---|---|
| `play` | the time of each page: `20s`, `2m`, `1h`, brought between 5 s and 1 h; `0` for no loop | the reader's own choice, else 20 s |
| `pages` | the pages, by name or display name, separated by commas (`%2C` for a comma of a name) | the reader's own choice, else every page shown |

- **Rights are those of the session.** The address picks among the pages the server gave this caller and shows them: a hidden, tooltip or
  drillthrough page it names is left out, and model roles apply as in any view.
- **What the server sees**: one view with its event stream open, which is a use of the view, so that it is not closed as idle. The pages turn in the browser, on
  the figures of the last snapshot: a turn sends no request. A pause sends the page shown, as a click on its tab.

## The reports of a workspace

`crates/mcp/src/http/reports.rs`: what a reader may go to from the home of a phone
([interface.md](browser-app.md#the-reports-of-a-server)). For readers only, every caller of a `--read-only` server among them: an
editor and an embed token are refused (403).

| Request, under `/w/<id>/view/` | Answer |
|---|---|
| `GET api/reports?v=<view>` | `{version, reports: [{id, name, folder, refreshed, picture, known}], more, truncated}`: the `.pbix` and `.pbip` files of the workspace, 500 at most, links and folders starting with a dot left out. `more`: some are still to be looked at, ask again |
| `GET api/reports?v=<view>&names=1` | the same without opening any file, for a reader without model roles |
| `GET api/reports/picture/<name>?v=<view>` | the picture of one, a PNG 640 pixels wide at most |
| `POST api/interact?v=<view>` with `{"action": "open_report", "report": "<id>"}` | the page's own view reads that report from now on; 404 with one same sentence for a report that is not there and one the reader may not open |

- **Whose reports.** A reader without model roles may read every file of the workspace, so each report is listed. A reader held to
  roles is told of a report once it was opened under those roles and they hold there: a report whose model lacks one of them, whose
  filter fails or that does not open is not listed, and its name is refused as a name that does not exist. While reports are looked at, `more`
  says that there is work left, not what it is about. The list is of one workspace: another one of the same server has its own address and its own sign-in.
- **The picture** is the page the report opens on, as its author saved it, drawn under the reader's own roles, user, custom data and
  language, and kept under them, whole: a reader held to others is not given it, by its name either. None when the visuals take more than
  2 s, or the file is over 256 MB.
- **What it costs.** One report is looked at at a time on a server, in a session of its own that goes at once, so the copies readers read
  (`--viewer-copies`) stay in place; none while the memory is nearly full. An answer comes after 0.7 s or so, or after the report being looked
  at. What was seen is kept until the file changes (2,000 reports and 32 MB of pictures at most per workspace; ten minutes for one that did not open).
- **The view.** The report chosen is the page's alone: the reader's other pages and their MCP calls keep theirs. The page takes no place among the
  document views (`--max-views-per-user`). What a signed-in reader left in each report comes back ([auth.md](auth.md#the-viewer-in-a-browser)); on a
  server without sign-in, the page keeps it while it is open. A report that does not open leaves the view where it was.
- **The login cookie.** The list and `open_report` take it, as every request of the page's own view: the second with the page's
  interaction token and from the same origin. `POST api/session`, which makes a view, still takes none.
- **The address** names the report (`?report=<id>`), so a page opened again shows the same one. It gives no right: the server answers as above.

## Not done

- One caller's query can use the whole memory limit of the server; `dax.memory` bounds each query.
