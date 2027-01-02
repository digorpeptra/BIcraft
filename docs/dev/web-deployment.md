# How the server is made

`bicraft-cli serve` puts a folder of workspaces on a network. This page says how it works inside: the connections, MCP over HTTP, the session of a workspace and those who share it, the files, the
pages for people, the stop. What it was before, and the measures: [the history](../history/web-deployment.md).

| Subject | Page |
|---|---|
| How to run it, and every option | [Running the server](../server/web-deployment.md), [every setting](../server/settings.md) |
| Who may call, and what each role may do | [auth.md](auth.md) |
| What a session may reach: paths, commands, network, time, disk; `--read-only` | [server-mode.md](server-mode.md) |
| Attacks, each with its test | [security.md](security.md#attacks-on-a-server-each-with-its-test) |
| The image, the charts, the workspace controller | [kubernetes.md](kubernetes.md) |

A file named here without a folder is in `crates/mcp/src/http/`.

| Part | Where |
|---|---|
| Reading a request, writing an answer, connections, TLS | `crates/http` (`bicraft-http`) |
| Who the caller is, what they are granted | `crates/auth` (`bicraft-auth`) |
| `HttpServer`: its settings (`HttpConfig`), its state, the order of the checks, MCP | `crates/mcp/src/http.rs` |
| The lock of a session | `rwgate.rs` |
| What readers read | `readview.rs` |
| The pages, their views, browser logins, embed tokens, the control channel | `viewer.rs`, `logins.rs`, `keptviews.rs`, `embedlists.rs`, `reports.rs` |
| Files | `files.rs`, `crates/opc/src/extract.rs` |
| Probes, stop, idle close | `ops.rs` |
| Log and figures | `reqlog.rs`, `metrics.rs` |
| Options, signals, exit code | `apps/bicraft-cli/src/serve_cmd.rs` |

What a change must respect:

- **Standard threads, no async runtime, no HTTP framework.** One connection carries one request, on one thread. So a second request on a connection is never read, and what belongs to a request
  lives in a thread-local (the caller, the log line, the client's certificate).
- **`HttpConfig::default()` is not `serve`'s default everywhere**: the program lowers the DAX time to 120 s and always sets a memory limit. A new option gets its field, its arm in
  `serve_cmd.rs`, its row in [every setting](../server/settings.md) and, if a cluster needs it, its value in the charts.
- **Nothing is ever saved for anyone.** No answer names a folder of the server; no log line and no metric carries a formula, a value or a file's name.

## From a connection to an answer

### Threads

| Thread | Does |
|---|---|
| `bicraft-mcp-http` | accepts (`bicraft_http::accept_loop`): a blocking accept, ended at the stop by a connection the waker thread makes. Do not poll instead: each request would wait for the poll |
| `bicraft-mcp-http-conn` | one for each connection: the TLS handshake, the request, the answer |
| `bicraft-watch` | one for each running tool call: sees the client leave, keeps the stream alive, tells the progress |
| `bicraft-left` | one for all the requests of pages: sees the readers who left (`departures.rs`) |
| `bicraft-rest` | gives freed memory back to the system once nobody has asked for a second (`rest.rs`, [memory](memory-and-files.md#what-the-allocator-keeps)) |
| `bicraft-mcp-idle` | closes unused workspaces, with `--idle-timeout` |
| `bicraft-tokens`, `bicraft-tls` | read the tokens' and certificates' files again when they change, every 5 s; a bad file leaves the former in force |
| `bicraft-kept`, `bicraft-embed` | write what readers left in their reports; take in the embed tokens other servers revoked |
| `bicraft-metrics` | the port of the figures, with connections of its own |

### Bounds of a connection

| Bound | Value | Past it |
|---|---|---|
| Connections open, in all and for one address | `--max-connections` 128, `--max-connections-per-address` 32; an IPv6 client counts by its /64 (`peer_key`) | 503 `busy`, written by the accept thread |
| Head | 16 KiB, 64 headers, 2 KiB of address, 10 s for all of it | 431, 414, 408 |
| A header that must be alone (`UNIQUE_HEADERS`, `Authorization`, the proxy's headers), sent twice | | 400 |
| Body | `Content-Length` only, never chunks; read in 60 s on MCP | 411, 408 |
| A client slow to take its answer | 30 s for one write; over the answer, 30 s of waiting, then 4 KiB for each second more (`Patience`) | let go |

The event stream of a page is taken off its address's count (`Connections::exempt`) and counted for its reader, 32 each: otherwise the pages open behind one proxy would leave no connection for
their requests. All streams together take half of the connections at most.

### Order of the checks

`respond`, then `serve`, in `crates/mcp/src/http.rs`; [auth.md](auth.md#order-of-the-checks) lists every step with its answers. What the order holds to:

- **The probes come first**, before the `Host` check, because a kubelet sends the pod's address. Then the stop: 503 to everything else.
- `Host` comes before any route, against a foreign site that points its name at the server.
- **Nothing before the caller is known may tell whether a workspace exists**, and one they may not open answers as a missing one.
- The body is read last, once its length and its type are accepted.

A workspace is a real folder directly under the root, named exactly as in the address (`State::workspace_dir`): a link to another workspace, or another case of its name, is 404.

Paths are taken out of every answer by `paths.rs`, error messages and snapshots included ([paths in answers](server-mode.md#paths-in-answers)).

## MCP over HTTP

One revision of the protocol is served, `2026-07-28` (`HTTP_PROTOCOL_VERSION`), its Streamable HTTP binding. The program on stdio speaks [older ones](mcp.md). The tools and their schemas are the
same; over HTTP the list leaves out what the caller may not run (`server_tool_definitions_for`).

**There is no session of the protocol**, so no handshake, no `Mcp-Session-Id` and no stream to resume: each request says all it needs. BIcraft does hold a state, the open model, so **the address
names the workspace**. A tool parameter would have changed every schema and every prompt.

### Requests and answers

One JSON-RPC message for each `POST`. `GET` and `DELETE` are 405.

| Method | Answer |
|---|---|
| `server/discover` | versions, capabilities, instructions |
| `tools/list` | the tools, with `ttlMs` (an hour) and `cacheScope: "private"` |
| `tools/call` | the tool's result: an event stream when the client accepts `text/event-stream`, else one JSON object |
| a notification | 202, no body |
| anything else | 404, `-32601` |

Every result has `resultType: "complete"` and, in `_meta`, the server's name and version; an editor's tool result also has the session's revision ([below](#a-change-made-on-an-old-state)).

What the revision asks of a request, checked by `check_headers` and `check_meta`:

| In the headers | Must equal in the body |
|---|---|
| `MCP-Protocol-Version` | `params._meta["io.modelcontextprotocol/protocolVersion"]` |
| `Mcp-Method` | `method` |
| `Mcp-Name` | `params.name` of `tools/call`; may be written `=?base64?…?=` |

`params._meta["io.modelcontextprotocol/clientCapabilities"]` is required too.

### Error codes

| Code | HTTP | When |
|---|---|---|
| `-32700`, `-32600`, `-32602` | 400 | not JSON; not one request (a batch, an answer); wrong or missing parameters, an unknown tool |
| `-32020` | 400 | a header is missing or does not equal the body |
| `-32022` | 400 | another version, or `initialize`; `data` names the versions served |
| `-31001` | 503, `Retry-After` | the workspace is busy: its queue or its line is full, or 64 workspaces are open |
| `-31002` | 404 | no such workspace, or not for this caller |
| `-31003` | 401, 403, 400 | the sign-in, with `WWW-Authenticate` |
| `-31004` | 503 | the server is stopping |
| `-31005` | 429 | a rate limit |

BIcraft's own codes stay outside the range JSON-RPC and MCP reserve. A command that fails is not one of these: it is a result with `isError` ([errors](mcp.md#errors)). Also 403 for an
`Origin` that is not allowed (agents send none), 406, 411, 413 and 415 for the headers of the body.

### Cancelling and progress

**A client cancels by closing the stream of its request.** `Watcher` looks at the connection every 50 ms and raises the call's flag; the work sees it wherever it looks at its time
([stopping a question](engine.md#stopping-a-question)). Nothing more is written for that request, and a refresh or a save stopped so leaves the files as they were. A client that closes only its
sending side counts as gone.

While a call runs, the stream gets a comment every 15 s. A request with a `progressToken` gets `notifications/progress` each second instead, with what is being done (`stdio::Doing`).

### When the protocol changes

`HTTP_SUPPORTED_VERSIONS` is what is offered. A new revision is read whole first (its headers, its error codes, its results' fields), then served beside or in place of this one; stdio is apart.
Tests: `crates/mcp/tests/http.rs` over real sockets, `hostile_requests_never_crash`, and the `http_request` fuzz target.

## Sessions of a workspace

A server holds several engine sessions for one workspace. All are made by `HttpConfig::session`, in server mode, under the same process-wide memory limit.

| Session | Whose | Lives |
|---|---|---|
| The workspace's (`Workspace`, `State::checkout`) | all its editors, agents and pages alike | from the first request that needs it to the idle close or the stop; 64 open at most |
| A document view's (`DocView::Edit`) | one editor, on one file ([mcp.md](mcp.md#document-views)) | until its tab closes, or `--view-idle` |
| A copy of a saved file (`readview.rs`, `Copy`) | all the readers of that file | 10 minutes after the last read; `--viewer-copies` at most |

**A view leaves in two times**: out of the list (`viewer::take_out`, the one way), then its session is dropped, outside the list's lock, which frees the journal of its unsaved edits. Who opens a file in between waits
(`leaving.rs`), so that the edits are offered. A call that waited for a session looks again, once it has it, whether a file is left to open in it (`Workspace::to_reopen`).

**The state of a page is not a session.** Each page loaded is a `Viewer`: an identity, a token and an `Interactions` (its page, slicers, selections and filters), a few kilobytes. It is given to a
shared session for the time of a question (`Session::snapshot_view`, `interact_view`). So a hundred readers of a model cost one model, or two while an editor has
unsaved edits, and one reader's click changes nobody else's page.

### What readers read

Readers see saved files, never an editor's work. `State::with_read_view` picks the session:

1. the workspace's own, when it is clean (no unsaved edit, query tab or script tab), has the reader's file open, and nobody saved that file elsewhere since it was read;
2. else the copy of the saved file, opened once and shared. When every copy is in use by others, the reader is told to come back;
3. else an empty session, when there is nothing saved.

- A copy is stale when the server wrote a file of the workspace (`disk_generation`), or when the file's `fingerprint` changed: sizes and times of its files, and their inodes on Unix. So a file
  replaced by another program is read again too.
- While `model.refresh` runs on the workspace's session, readers read the copy at once: the last data that was saved.
- A reader's `file.open` is theirs alone: it names the file they read from now on, and touches no session.
- The copies and the document views are looked over when somebody asks for their workspace, and by the idle thread. Without `--idle-timeout`, those of a workspace nobody asks for stay.

### Two editors on one report

The editors of a workspace share its session, so each sees the other's change at once.

- Each undoes and redoes **their own steps**: `bicraft_engine::author` names who makes each call ([undo](mcp.md#undo-redo-and-atomic-batches)).
- A formula or a query edited while the other changed it is refused once, then may be replaced. Opening another file is refused while the other has unsaved edits. A value set in one go (a
  title, a position) is the last one's.
- Two sessions on one file (two tabs, or a tab and the workspace) do not see each other: each remembers the revision of the file it read (`Workspace::file_seen`), and the second to save is told
  ([document views](mcp.md#document-views)).

Tests: `crates/engine/tests/model/two_editors_tests.rs` (random days; `BICRAFT_EDITOR_DAYS` runs more), `crates/mcp/tests/http_viewer/editors.rs`, `two_editors_for_a_day` in the browsers.

### A change made on an old state

A session's revision goes up after each call that may have changed it. `State::revision_floor` starts a new session above the last one's revision and above the clock in milliseconds, so **a
revision never comes back**, not even after an idle close or a restart. A client reads it in `_meta["io.bicraft/revision"]` or with `session.revision`, and gives it as `expected_revision` to
`run_command` or `batch`: when the session has moved, the call fails with `revision_conflict` and nothing runs. Without it, the last writer wins. When only values queried live were read again meanwhile, the call runs.

**What a dialog writes back is merged.** Any command takes `read_revision`, the revision at which its caller read what it writes; the app's dialogs and the tabs of Script TMDL send it on a
server. What others did since is taken out of the session, the write is compared with that, and it is made beside their changes, as one undo step of its author. Where both changed the same
thing nothing is done, and the answer names it (`history.rs`, `settle`). Changes older than the undo history are not told apart.

## Concurrency on one workspace

Workspaces never wait for each other. On one session, reads run side by side and changes run alone.

### Reads and changes

`tools::runs_shared` decides. A call is a read when it is `list_commands`, or one command whose server policy is `Effect::ReadOnly`, without a parameter that makes it write (`report.render
{out}`) or swap something in the session (`cache_abf`). A `batch` is always a change, and so is a call that first has to open a file again.

**The compiler proves it**: a read runs through `Session::execute_shared(&self)`, and the table `SHARED` (`crates/engine/src/shared.rs`) gives each read-only command a function that takes
`&Session`. A new read-only command needs its row there, or a reason in `EXCLUSIVE_READS`; a test compares the table with the policies. What used to be put in the session for the time of a
call is in `crates/engine/src/call_scope.rs`, on the calling thread: the cancel flag, the language, the roles, the author.

### The line at the session

`SessionLock` (`rwgate.rs`) is a small gate of our own, because the platform's lock promises nothing about fairness.

- **A waiting change stops new reads**, so a stream of reads never starves an edit.
- Reads wait in line in the order they came, those of a caller who has fewer running first. One caller never takes the last place of `--max-concurrent-reads`.
- Past `--max-waiting-reads` in line, a viewer's or a reader's read is refused at once (`Retry-After: 2`); it waits 60 s at most. One whose client left gives up its place.
- **An editor's command does not stand behind a reader's long question.** After 250 ms (`PATIENCE`) it asks those that can to give way: they stop and begin again, once, on the copy of the saved
  file, and the readers who come meanwhile go there at once. A page being drawn for a reader, and a reader's export, are asked too.
- **An editor's question goes on beside the session** (`beside.rs`). It reads edits no file has, so it begins again on a session of its own, made of the saved file and those edits. One for
  each workspace, while the server's memory has room; not where rows are in no file or a source is asked live (`Session::can_be_beside`): the command then waits.
- **While `model.refresh` has the session**, its editors' reads and pages go to such a session too, made once, by the first who asks.
- An upload over the open file, or its deletion, asks the questions to give way, and they wait for the new file.
- **A thread that does not come back** (`overdue.rs`): 30 s after the time of a read is over, the thread that watches its connection answers for it, and the log says `overdue`. Its place on the
  session is still held. Edits are not answered for: they may still be done.
- Editors' tool calls have places of their own, `--queue`, running and waiting; past them, 503. Pages and readers take none: they would fill it, and agents would be told "busy" beside an idle
  engine (`waiting_viewer_reads_leave_the_tool_call_queue_to_tool_calls`).

### Questions side by side in the engine

An evaluation holds the caches of its session for as long as it runs. Another one that finds them held does not wait long:

| Part | What it does | Where, in `crates/engine/src/` |
|---|---|---|
| Fork | after 50 ms, or at once behind a question that has run for 1 ms, it starts from what the holder published: the open file, weak links to the decoded columns, the prepared sums. It gives back what it made | `preview_fork.rs` |
| Loan | the scans and tables the store keeps, the rows the slicers keep, the iterators and the clicked slicers are lent to the forks, never copied | `preview_eval_lent.rs` |
| Made once | what several need at the same moment (a column, the rows a role keeps, a grouped scan) is made by the first | `preview_making.rs` |
| Answers | a visual's answer is kept for all who see the same rows, and given whatever runs | `preview_answers.rs` |

- What was made for one state of the session is never used for another: revision and generation of the data are compared, and what does not fit is dropped.
- **An answer is kept under whose rows it was computed from**, compared whole: callers under other roles never meet. One that read `USERPRINCIPALNAME()`, `USERNAME()` or `CUSTOMDATA()` is its
  caller's alone.
- A thing being made has a level, and its maker waits only for things of a lower level: nobody waits in a ring.
- Each question has its own budget, and all reserve from one pool ([one query's memory](memory-and-files.md#one-querys-memory)). A fork's columns count in the session's budget only once
  given back.

Test: `many_readers_tests.rs` compares what questions answer together with what each answers alone.

## Many readers

What was found to make readers wait, and must not come back:

- **Each page open holds a connection** for its events; one thread serves them all (`streams.rs`), so nothing there may wait. See [the bounds](#bounds-of-a-connection).
- **The same question for each reader.** It is evaluated once; the others who ask it meanwhile wait for the answer, not for the engine.
- **A state for each user of a role.** Rows that roles keep are shared by all who keep the same rows, 32 sets at most (`MAX_SECURED`, `preview_rls.rs`). A role that names its rows costs one
  set for everybody; a *measure* that reads the user's name costs one for each person.
- **Pages nobody looks at.** The first snapshot of a page computes the page shown only; its event stream asks again for the others and for the checks (`SnapshotLimits::shown_page_only`).
- **Readers who left.** Their evaluation stops, and nothing half made is kept.
- **The same snapshot built again.** A view that asks again while nothing it shows changed is answered from the bytes it was given (`KeptSnapshots`, 16 MiB for a workspace). Its key, `SnapKey`,
  holds all the answer depends on (the model's part is shared by the pages that see the same, `KeptModels`): the session's `snapshot_stamp`, the view's own count, how it reads the session, roles, language, the minute when a filter follows the clock. **Something new
  that a snapshot shows goes in that key.** The last command is put in fresh. The checks of the model and the report are kept too (`ValidationCache`, `crates/engine/src/snapshot.rs`).

The container image answers as the program outside it, 3 ms later a step with its static build; nginx before it adds 1 ms ([measures](../history/web-deployment.md#many-readers)).

Left: the report's part of a snapshot is built for each view ([G485](../history/gaps-done.md#g485-many-readers-on-one-server-what-is-left-2026-12-24-closed-2027-01-01)); a few kinds of scans are made by each question
([G836](../history/gaps-done.md#g836-several-evaluations-at-once-what-is-left-2026-12-25-closed-2027-01-01)).

## Files

`/w/<id>/files/…` lists, downloads, uploads, unpacks and deletes ([the requests](../server/web-deployment.md#files-in-and-out)). Editors write, readers without model roles download. The paths go
through the same sandbox as the commands' ([path rules](server-mode.md#path-rules)).

- **A file takes its place whole.** The body goes by pieces of 64 KiB to a new file in `.bicraft-tmp/`, in the workspace so on the same volume, is synced, then renamed over its target. The
  folder is the server's: no route lists or reads it, and it is emptied at the start and at the stop. Therefore **one server only may write under a root**.
- What can be refused is refused before the body is read (length, quota, a target that exists without `Overwrite: T`), then checked again at the end.
- **A link in the last place is the entry itself**: a deletion removes the link, an upload replaces it (`entry_path`). Nothing is written or deleted through a link that leaves the workspace.
- A body that stands still for 30 s, or lasts 2 hours, is dropped.
- A download has a sandboxing policy, `no-store`, and a name written twice, in ASCII and in UTF-8 (`content_disposition`).
- **An archive** goes to a folder of its own first. `bicraft_opc::for_each_zip_entry` counts what is really decompressed: 50,000 entries, 4 GiB each, 8 GiB in all, 1,000 times the compressed size
  past 1 MiB. Then each file is moved: each is whole, the set is not.

### An upload over an open file

`commit` takes the workspace's upload lock and the locks of its sessions, 30 s at most, so it never falls in the middle of a call. For each session that has the file open:

| The session | An upload | A deletion |
|---|---|---|
| clean | is closed; its next call opens the new file | is closed; nothing is opened again |
| with unsaved edits | the edits are put back on the new file from the journal ([rebasing](recovery.md#rebasing-onto-a-new-file)); `merged` says how far each got | 409 |
| the same, without a journal or with `X-Bicraft-Merge: F` | 409 | 409 |

The readers' copies of the file are closed first. Tests: `crates/mcp/tests/http_ops.rs`, and `crates/mcp/tests/http_docviews.rs` for the merges.

## The pages on a server

`viewer.rs` serves the pages for people under `/w/<id>/view/`. They are those of `bicraft-cli view` ([the viewer server](viewer.md#the-viewer-server)), with an identity, and a view for
each page.

| Route, under `/w/<id>/view/` | Answer |
|---|---|
| `GET` the folder itself | leads to `app/`; the older HTML page with `--ui html`, or in a build without the app |
| `GET app/` and its files | the browser app; each load makes a view, its id and token written in the page |
| `GET embed/` and its files | the app for another site's frame, without a credential ([embedding.md](embedding.md)) |
| `GET api/state?v=` | the view's [snapshot](viewer.md#the-snapshot) |
| `GET api/first?v=` | the first page of a phone, drawn by the server, with the snapshot |
| `GET api/events?v=` | server-sent events: `snapshot` each time the view should ask again |
| `GET api/asset/…`, `api/font/…`, `api/contrast/…`, `api/drawn/…` | an image, glyphs, a page drawn by the server |
| `POST api/interact?v=` | a click, a read under the view's state, or an export; `api/download/<id>` then gives the file |
| `POST api/session` | a view for a program, or a [document view](mcp.md#document-views); never with the browser's cookie |
| `POST api/close?v=`, `POST api/logout?v=` | ends the view; ends the browser's login |
| `GET api/reports?v=` | the reports a reader may open ([server-mode.md](server-mode.md#the-reports-of-a-workspace)) |
| `POST login`, `GET login/<code>` | the one-time link ([a browser's credentials](auth.md#the-login-link-and-the-cookie)) |
| `embed-token`, `embed-tokens`, `embed-revoke` | an owner's |
| `api/control…` | [the control channel](#ui-control-channel) |

- Whose a view is, what a request that acts must show, how many views one identity holds and what a reader's snapshot leaves out: [auth.md](auth.md#the-viewer-in-a-browser).
- An event stream sends an event when the view, the session or the files changed, and each 250 ms while figures are awaited. The event only says to ask again: the page fetches the state. It ends
  with the right that opened it, or with the server.
- A document view's stream follows its own session and the files, not the workspace's commands.
- There is no route that starts a program on the server: the page offers the saved file instead.

### UI control channel

With `--viewer-control`, an editor's agent drives that editor's own open page. What the channel is, and its client: [interface.md](interface.md#control-channel-in-the-browser); the relay is
`crates/view/src/control.rs`, one for each workspace.

| Route, under `/w/<id>/view/api/` | Who |
|---|---|
| `POST control[?v=]`, `GET control` (the caller's views) | the agent: an editor's credential, never the cookie, **and** the control token in `X-Bicraft-Control` |
| `GET control/events?v=` | the page |
| `POST control/reply?v=` | the page that took the request, with its view's token |

- **Two secrets.** The first says who asks, the second that the operator allows it. The token is new at each start, written to an owner-only file (`control-serve.json` beside the app's
  settings, or `--viewer-control-file`), never printed, and removed at the stop. `BICRAFT_VIEWER_CONTROL_TOKEN` gives it instead, where no file can be written.
- **A web page cannot use the agent's route**: `Origin` or `Sec-Fetch-Site` is a 403 even with both secrets.
- A request goes to a page of the caller's own identity: the one `v` names, the one that opened the document view `v` (it switches to that tab first), else the one connected last. None: 503.
- The page runs it with its own credentials, so the channel gives no right the identity lacks.
- Bounds: 200 requests a second and `--queue` waiting for a workspace, 1 MiB for a request, 48 MiB for a reply, 60 s. A request no page took by then never runs.

Tests: `crates/mcp/tests/http_control.rs`, `apps/bicraft-cli/tests/browser_control.rs`.

## Probes, stop and idle close

### Probes

`/healthz` is 200 while connections are accepted. `/readyz` is 503 while the server stops, or above `--ready-memory-percent` of the memory limit. Their body is one word. At the cap of
connections they get the same 503 as everybody: a liveness probe needs several failures before it acts. They answer on the port of the figures too, for a server that asks every client for a
certificate. On a pod of the controller, `/readyz` also says that it applies readers' scopes ([gateway](kubernetes.md#the-gateway)).

### Stopping

The first signal (SIGTERM, SIGINT, SIGHUP, Ctrl+C, Ctrl+Break, or the end of standard input with `--drain-on-stdin-close`) starts `HttpServer::drain`; a second one ends the process.

1. `/readyz` and every new request answer 503. The port stays open, so that late callers read a reason. Event streams end.
2. Running requests have `--shutdown-grace`.
3. Then the flags of the calls are raised and transfers stop; 5 s more are allowed.
4. The port closes. Every session is dropped **without saving**; a workspace with unsaved work is named in the last line.
5. The temporary folders go. The exit code is 0 when nothing was lost, 3 otherwise (`DrainReport::clean`).

### Idle close

With `--idle-timeout`, a workspace without a request for that time is closed (`reap_idle`), and what it had open is remembered (`Reopen`: the path, the data's folder and file, language, culture,
date). The next call opens it again first. The undo history is lost. **A session with unsaved edits is never closed so**: the log says it once.

A request counts itself in `Workspace::pending` under the same lock as the reaper looks at it, so none is closed between its choice and its use.

Tests: `crates/mcp/tests/http_ops.rs`. The clock of idleness can be moved by a test (`IdleClock`): do not wait in one.

## What is kept, and what several servers share

| What | Without a folder | With one |
|---|---|---|
| Unsaved edits | lost at the stop | `--recovery-dir` ([recovery.md](recovery.md)) |
| The file a workspace has open | opened again by who comes | either folder: the workspace opens it by itself (`lastopen.rs`) |
| Browser logins, sessions a provider ended, what readers left in reports | in memory | `--viewer-logins-dir`: `viewer-logins.json`, `ended-sessions.json`, `viewer-kept/` |
| Embed tokens issued and revoked | in memory | the same folder: `embed-issued.json`, `embed-revoked.json` |
| Sums made for the reports, files found sound | made again | `BICRAFT_AGG_CACHE`, `BICRAFT_CHECKED_FILES` |

Several servers of one folder must all be [`--read-only`](server-mode.md#read-only-servers). With the same logins folder they share **the logins, the sessions
a provider ended and the embed tokens' lists**: each change is made under a lock file, over what the others wrote, and looked for each second (`folder.rs`, `logins.rs`, `embedlists.rs`). The
views and the rate limits belong to one process, so a reader stays on one server; one sent to another stays signed in.

## Logs and metrics

What each field and each series means is in [watching the server](../server/monitoring.md); how the charts scrape it, in [kubernetes.md](kubernetes.md#metrics-in-a-cluster).

- **The log never carries model data.** `reqlog.rs` writes from fixed lists: route, method, tool, command, outcome. What a client sent and is not on a list becomes `other` or `unknown`. No
  user is named, and none is hashed: a hash of an address is found again with a dictionary. `the_json_log_never_carries_model_data` asks with a word of its own and looks for it.
- A new route of the pages gets its word with `reqlog::view`, a new error code its word in `error_kind`.
- **Metrics cost atomics only** on the way of a request; the rest (memory, open workspaces, journals) is read when they are asked. A scrape never locks a session. `cost_per_request`, an
  ignored test, measures it.
- **Labels are bounded**: routes, 26 status codes, the engine's own command ids. A workspace's name is a label only with `--metrics-workspace-label`, for 1,024 at most.
- The port of the figures is another listener, without a sign-in: the server's own port never answers `/metrics`.
- A new series goes in `metrics.rs`, in [watching the server](../server/monitoring.md#every-series), and in the dashboard if it is worth a look.

## Load tests

| Command | What it plays | Judges |
|---|---|---|
| `cargo xtask load --bin BICRAFT` | 1, 8, 32 and 128 clients with a mix of pages, clicks, questions and tool lists, on a small model | throughput, delays, refusals, memory, threads |
| `cargo xtask readers gen`, `run`, `first` | people who open a report, change page, click, scroll, export and leave, some under roles, one in five in the middle of a request | the time from the click to the figures; **each answer against the one a reader alone gets** |
| `cargo xtask readers mixed` | readers of five reports while they are edited and refreshed | each answer against a state the report had; no name a role hides |
| `cargo xtask concurrency-bench` | the same question several times at once | side by side against one after the other |

A fresh server for each count, a release build, and nothing else at work on the machine ([benches.md](benches.md#before-you-believe-a-figure)). A gain that changes an answer is no gain.

What they settled, and why the defaults are what they are:

- **`--queue` 8.** A longer queue refuses less and answers later, for no more answers a second, once the processors are full.
- **`--max-connections-per-address` 32.** Raised, it trades refusals for waiting. Behind a proxy it is the cap of everybody.
- **`--max-concurrent-reads` 4.** About the number of processors: more only share them.

The tables are in [the history](../history/web-deployment.md#load-tests). Not measured yet: the container's image, a proxy or a second machine between them
([G485](../history/gaps-done.md#g485-many-readers-on-one-server-what-is-left-2026-12-24-closed-2027-01-01)), and more than four processors
([G1104](../history/gaps-done.md#g1104-a-server-of-0160-beside-the-one-of-0152-what-is-left-2026-12-29-closed-2027-01-01)).
