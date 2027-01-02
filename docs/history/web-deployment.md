# Serving BIcraft on the web from Kubernetes

Status: plan, 2026-10-25, written against `main` 62998b0. Implemented since (2026-10-26): the path
sandbox and command policy (`docs/dev/server-mode.md`), the shared `std` HTTP crate, MCP over
Streamable HTTP at `2026-07-28`, the cancel flag, `bicraft-cli serve` with the sandbox wired in, and
authentication with a workspace ACL, which lets `bicraft-cli serve` leave loopback (`docs/dev/auth.md`,
branch `feat/auth`), and the operations lot: file upload and download per workspace, the probes,
the graceful drain on SIGTERM and the idle close (section "Operating `bicraft-cli serve`", branch
`feat/serveops`), and the Kubernetes packaging (2026-10-27, branch `feat/deploy`): the image, the Helm
chart, plain manifests and their checks (`docs/dev/kubernetes.md`). Stage 1 is complete except the
viewer (moved to stage 2). Stage 2 so far: reader access (2026-10-27, branch `feat/roles`, `docs/dev/auth.md`
"Roles"): reader grants, read-only commands declared by each engine command, refusals over MCP
HTTP and on the file routes; observability (2026-10-27, branch `feat/metrics`, `docs/dev/kubernetes.md`
"Observability"): JSON request logs, the Prometheus `/metrics` listener, Helm and manifest wiring and
a Grafana dashboard; the workspace controller (2026-10-28, branch `feat/controller`,
section "Workspace controller (stage 2)", `docs/dev/kubernetes.md` "The controller"); the viewer's server mode (2026-10-28, branch `feat/viewer`, `docs/dev/kubernetes.md`
"Viewer", `docs/dev/auth.md` "The viewer in a browser"): `/w/<id>/view/` with the MCP endpoint's
authentication and ACL, private views per browser page, readers on saved files (shared read-only
copies, private `file.open`), browser login by trusted header or one-time URL. The rest is plan.

## Résumé (français)

**Oui, BIcraft se porte bien dans Kubernetes.** Le binaire est un exécutable Linux statique (musl,
~22 Mo, aucune dépendance Windows à l'exécution) : image minuscule, sans root, système de fichiers
en lecture seule. État au 2026-10-26 (étape 1, réservée aux agents) :

**Fait**

1. **Bac à sable de chemins et politique de commandes** (`docs/dev/server-mode.md`) : en mode serveur,
   chaque chemin passé par un outil est résolu sous le dossier de l'espace de travail (chemins
   absolus, `..`, liens qui sortent : refusés) ; `file.open_in_desktop` est interdit et le
   connecteur Databricks n'a le réseau que si l'opérateur l'autorise.
2. **MCP sur HTTP** (Streamable HTTP, révision `2026-07-28`, la plus récente, sans sessions de
   protocole) : `bicraft-cli serve --root DIR`, un espace de travail par sous-dossier, à l'URL
   `/w/<espace>/mcp` ; une session moteur par espace, appels sérialisés avec file bornée, espaces
   en parallèle, annulation quand le client ferme le flux.
3. **Authentification** (`docs/dev/auth.md`), trois modes combinables : jetons JWT OIDC / OAuth 2.1
   selon la spécification d'autorisation MCP (métadonnées RFC 9728, en-tête `WWW-Authenticate`,
   découverte et JWKS avec rotation des clés, audience liée au serveur ; Entra ID, Google, Okta,
   Auth0, Keycloak…), en-tête d'identité posé par un proxy d'authentification de confiance
   (oauth2-proxy, Pomerium, Authelia…), jetons d'API statiques stockés hachés pour les agents et
   la CI. Une ACL associe identités, groupes et rôles aux espaces de travail ; un espace interdit
   répond comme un espace inexistant. Sans authentification, le serveur reste limité au loopback ;
   avec, il peut écouter sur le réseau (derrière un ingress TLS).
4. **Exploitation** (section « Operating `bicraft-cli serve` ») : téléversement et téléchargement des
   fichiers par espace (`/w/<espace>/files/`, mêmes authentification et ACL, écrits en flux puis
   renommés atomiquement, jamais de lien créé, pas d'écrasement sans `Overwrite: T`), projet PBIP
   zippé extrait sans risque (zip-slip, liens, bombes refusés) ; sondes `/healthz` et `/readyz`
   sans authentification ni donnée ; arrêt propre sur SIGTERM / Ctrl+C (503 pour les nouvelles
   requêtes, délai de grâce, requêtes DAX longues annulées, **jamais d'enregistrement implicite**,
   code de sortie 0 ou 3) ; fermeture des espaces inactifs, rouverts à la demande.

5. **Kubernetes** (`docs/dev/kubernetes.md`) : image `FROM scratch` (binaire musl statique, UID 65532),
   chart Helm générique (un espace de travail par release, PVC, NetworkPolicy, sondes, sécurité
   « restricted », mémoire du pod = `BICRAFT_MEMORY_LIMIT`, sa moitié et 256 Mio), manifestes simples, contrôles
   `cargo xtask deploy check|smoke|kind-smoke`.

**Reste à faire** :
mode serveur du visualiseur, contrôleur d'espaces, rôle lecteur, métriques (étape 2) ;
durcissement production (étape 3). Topologie recommandée : un pod par modèle (5,4 Go à 100 M
lignes, 6,9 Go avec agrégations ; ouverture 0,44 s une fois le fichier sur le volume du pod).

**Gouvernance des données** : les fichiers clients ne quittent jamais le contrôle de leur
propriétaire sans son accord explicite. Chaque opérateur choisit et contrôle son cluster ; rien
n'est déployé, publié ni envoyé ailleurs sans validation.

## Decisions (user, 2026-10-26)

These answer the open questions at the end of this note. Where an earlier section says otherwise,
this section wins.

1. **Where it runs: both** the user's own clusters and clients' clusters. **BIcraft is open
   source**, so the deployment must be generic: a Helm chart and plain manifests with every value
   configurable, nothing tied to one cloud. The operator of each cluster owns its data and approves
   its environment; the governance rules below are written for any operator.
2. **Storage: one `PersistentVolumeClaim` per workspace** (`ReadWriteOnce`). No object-storage
   backend in stages 1–2.
3. **Authentication: compatible with as many providers as possible.** Three modes, all standard:
   - **OIDC / OAuth 2.1 resource server** (the MCP authorization spec): BIcraft validates bearer
     JWTs from any OIDC issuer by discovery and JWKS (Entra ID, Google, Okta, Auth0, Keycloak,
     Authentik, Zitadel, Dex…); issuer, audience and claim-to-role mapping are configuration.
   - **Trusted identity header** behind an auth proxy (oauth2-proxy, Pomerium, Authelia, Traefik
     forward-auth, a service mesh). This also covers SAML and LDAP through the proxy or Keycloak.
   - **Static API tokens** for agents and CI, hashed in a Kubernetes `Secret`.
4. **Agents first, humans second.** Stage 1 is MCP over HTTP only. The viewer's server mode moves
   to stage 2.
5. **Model sizes are an admin setting.** Per workspace (with a deployment default): the pod's
   memory and CPU requests and limits, `BICRAFT_MEMORY_LIMIT` (since lot 5, `docs/dev/memory-and-files.md`:
   **pod memory limit = `BICRAFT_MEMORY_LIMIT`, half of it and 256 MiB**), `BICRAFT_MEMORY_BUDGET`, aggregations
   on/off, and the volume size. The process-wide cap the plan listed for stage 3 already exists.
6. **Databricks refresh: allowed.** The `NetworkPolicy` allows egress to the configured Databricks
   hosts only. The token is a per-workspace `Secret`.
7. **MCP protocol: the most recent revision only** (`2026-07-28` today) over HTTP. There is no
   legacy `Mcp-Session-Id` era on the HTTP transport. The stdio transport keeps its current
   versions.

Revised stage 1 (agents only): path sandbox and command policy; `std` HTTP module; MCP Streamable
HTTP at the latest revision with the workspace in the URL; the three auth modes; cancel flag;
`bicraft-cli serve` with upload, download and probes; Dockerfile and Helm chart; a kind/k3d smoke test.
Stage 2 adds the viewer's server mode, the workspace controller, ACL and metrics.

## Data governance first

BIcraft's test data includes client material (`AGENTS.md`, "Local-only test data"), and the
models a web deployment would serve are client models. Rules for any deployment built from this
plan:

- **The user picks and controls the cluster.** No deployment to a shared or third-party cluster,
  no image push to a public registry, no upload of a model to object storage, without the user's
  explicit approval per environment.
- **No data egress by default.** The server makes no outbound connection except the Databricks
  refresh (`refresh_model` / `model.refresh`, `crates/databricks`), which already needs a token
  (`BICRAFT_DATABRICKS_TOKEN`) and should be disabled by a server flag unless enabled per
  deployment. Kubernetes `NetworkPolicy` should deny egress by default.
- **Logs never carry model data.** Command names, durations, sizes and error kinds only: no DAX
  results, no table rows, no file names of client files at info level.
- **Deletion is real.** A closed workspace's files (PBIX, spill files) are removed from the pod
  volume; retention of uploaded models in storage is a user decision (open question 1).

## What exists today

| Part | Code | Network posture today |
|---|---|---|
| MCP server | `crates/mcp` (L6), `bicraft-cli mcp` | stdio only: newline-delimited JSON-RPC, hand-written, no async runtime. Revisions `2025-06-18`, `2025-03-26`, `2024-11-05` (`PROTOCOL_VERSION`, `SUPPORTED_VERSIONS`). One `Server` owns one `Session`; calls run strictly in order; `notifications/cancelled`, `ping` and the end of the input are heard while one runs ([mcp.md](mcp.md#cancelling-ping-and-progress)). Lines capped at 64 MiB (`MAX_LINE_BYTES`). |
| Live viewer | `crates/view` (L6), `bicraft-cli view PATH`, `bicraft-cli mcp --view` | plain `std` HTTP/1.1, `TcpListener`, one capped thread per connection. `start_with` **refuses non-loopback addresses**; every request needs a localhost `Host` (`host_allowed`, DNS-rebinding guard). POST routes need a per-run random token (`X-Bicraft-Token`) plus same-origin `Origin`/`Sec-Fetch-Site`. Bodies ≤ 64 KiB, read deadlines, write timeouts, connection caps, SSE keepalive every 15 s. No user authentication. |
| Engine session | `crates/engine` `Session` | one source, one model, one report, undo history, `data_root`, `cache_abf`, display settings. Commands run through `Session::execute`, inside `catch_unwind`. Nothing global stops several `Session`s per process; the memory budget is **per session** (`preview_memory.rs`), the scan thread pool is per process. |
| Settings | `crates/env` | every `BICRAFT_*` variable read through one place. Server-relevant: `BICRAFT_MEMORY_BUDGET`, `BICRAFT_SPILL_DIR`, `BICRAFT_SCAN_THREADS`, `BICRAFT_AGG_THREADS`, `BICRAFT_AGGREGATIONS`, `BICRAFT_AGG_SYNC`, `BICRAFT_DATABRICKS_TOKEN`. |
| Release build | `cargo xtask dist`, `docs/dev/releasing.md` | `x86_64-unknown-linux-musl`, static-pie, 22.0 MB binary, 8.1 MB archive; GitHub workflow also builds Linux arm64. TLS client only (rustls, Databricks). |

### Memory and timing figures to size pods

From `docs/history/benchmarks-log.md` (100 M-row star, 31 GB laptop) and `docs/dev/beyond-ram.md`:

| Fact rows | `file.open` | Peak working set |
|---|---|---|
| 1 M | 28 ms | 0.11 GB ¹ |
| 10 M | 68 ms | 0.84 GB ¹ |
| 100 M | 0.44 s | 5.40 GB, **6.90 GB with report-derived aggregations** |

¹ From the earlier tier table in `docs/history/benchmarks-log.md`; the other figures are from "Milestone 2"
(2026-10-25). The honest start at 100 M (process + `initialize` + `file.open` + one query) is
0.49–0.85 s for most queries.

- Since milestone 2 the first query no longer pays a separate decompression step (column reads
  are parallel). Aggregations are built by a **background thread** per session (`preview_eval_aggs.rs`, `BICRAFT_AGG_THREADS`, a quarter of
  the threads by default) after the first report queries; `BICRAFT_AGG_SYNC=1` builds them in the
  foreground.
- Under `BICRAFT_MEMORY_BUDGET` (or `dax.memory {budget}`), decoded columns are evicted LRU, the
  decompressed backup moves to a temp file in `BICRAFT_SPILL_DIR`, caches are capped. **Not
  counted** (`beyond-ram.md`): the package bytes themselves (about 0.9 GB at 100 M) and tables
  loaded from partitions. A pod's memory limit must therefore be *budget + package + headroom*,
  not the budget alone.
- `dax.evaluate` / `evaluate_dax_query` are bounded by `timeout_ms` (default 30 s, max 600 s) and
  a cap on row visits (`dax_query.rs`); the evaluator checks the deadline in its work counter
  (`preview_eval.rs`). There is no external cancellation flag yet.

## MCP over HTTP

### The spec moved: sessions are gone

The current MCP revision is **`2026-07-28`**. Verified on 2026-10-26 against
modelcontextprotocol.io (`/specification/latest` resolves to `2026-07-28`): pages "Transports",
"Streamable HTTP", "Versioning and Compatibility", "Overview" (`_meta`, error codes),
"Discovery", "Cancellation" and the changelog. Corrections to the first draft of this plan are
marked **(corrected)**.

The revision is **stateless**:

- **(corrected) There is no `initialize` / `notifications/initialized` handshake at all**, not just
  no session. Every request carries in `params._meta`:
  `io.modelcontextprotocol/protocolVersion` (string, **required**),
  `io.modelcontextprotocol/clientCapabilities` (object, **required**),
  `io.modelcontextprotocol/clientInfo` (optional, SHOULD), `io.modelcontextprotocol/logLevel`
  (optional). A request missing a required field is malformed: JSON-RPC `-32602`, HTTP `400`.
- **(corrected) `server/discover` is mandatory** for servers: result `supportedVersions`,
  `capabilities`, `instructions`, `_meta["io.modelcontextprotocol/serverInfo"]`. Clients may skip
  it and send any request directly.
- Version negotiation is per request: an unsupported version gets HTTP `400` with
  `UnsupportedProtocolVersion` **`-32022`**, `data: {supported: [...], requested}`. A modern-only
  server SHOULD name its versions in any error it returns to a legacy `initialize`.
- **(corrected)** Every result carries `resultType` (`"complete"`, or `"input_required"` for
  multi round-trip requests); `tools/list` (and the other list/read results) carry the cache hints
  `ttlMs` and `cacheScope` (`"public"` / `"private"`). Results SHOULD carry
  `_meta["io.modelcontextprotocol/serverInfo"]`.
- `ping`, `logging/setLevel` and `notifications/roots/list_changed` are removed; server-initiated
  requests are replaced by `InputRequiredResult` (MRTR); change notifications move to a
  `subscriptions/listen` request whose response stream stays open.
- Error codes: `-32000`..`-32019` legacy (new implementations SHOULD NOT use them),
  `-32020`..`-32099` reserved for the spec (`-32020` `HeaderMismatch`, `-32021`
  `MissingRequiredClientCapability`, `-32022` `UnsupportedProtocolVersion`). Application codes
  SHOULD be outside `-32768`..`-32000`.

Its Streamable HTTP binding (all confirmed):

- one endpoint, **POST only**; each JSON-RPC request or notification is its own POST; the client
  MUST send `Accept` listing `application/json` and `text/event-stream`; the reply to a request is
  `application/json` or an SSE stream scoped to that request (request-related notifications, then
  the response, which SHOULD end the stream; servers SHOULD send `X-Accel-Buffering: no`; no event
  ids, no `Last-Event-ID` resumption); an accepted notification gets `202` with no body;
- no protocol session: a server for this revision only SHOULD answer GET and DELETE with `405`,
  ignore `Mcp-Session-Id` (never mint or echo one) and ignore `Last-Event-ID`;
- mirrored headers, REQUIRED: `MCP-Protocol-Version` (must equal the `_meta` version), `Mcp-Method`
  (all requests), `Mcp-Name` (`params.name` for `tools/call` and `prompts/get`, `params.uri` for
  `resources/read`); values outside visible ASCII travel as `=?base64?…?=` and are decoded before
  comparing; a tool parameter can be mirrored as `Mcp-Param-{Name}` through `x-mcp-header` in its
  schema (optional for servers). Missing, malformed or mismatching: HTTP `400`, JSON-RPC
  **`-32020`**. Header requirements for notification POSTs are not defined by the revision;
- unknown method: HTTP **`404`** with `-32601` (the body tells it apart from a legacy server's 404);
- **cancellation = the client closes the request's response stream**; the server SHOULD stop work
  and MUST NOT send anything more for it (`notifications/cancelled` is stdio only);
- the server MUST validate `Origin` (`403` when present and invalid, body MAY be a JSON-RPC error
  without `id`), SHOULD bind localhost when local, SHOULD authenticate.

Revisions `2025-03-26` to `2025-11-25` used `Mcp-Session-Id` (minted at `initialize`, ended by
`DELETE`). Decision 7 above: BIcraft serves **only `2026-07-28` over HTTP**; stdio keeps
`2025-06-18`, `2025-03-26`, `2024-11-05`. The MCP authorization spec (OAuth 2.1
resource server) was verified with the authentication lot: `docs/dev/auth.md`.

### Consequence: BIcraft carries the workspace identity

BIcraft is stateful by nature: an open model, its report, its undo history, warm decoded columns
and aggregations. With no protocol session, the workspace must be named outside it. Proposal:

- **The URL names the workspace**: `https://host/w/<workspace-id>/mcp`. The ingress routes by path
  to the pod holding it (see "Topology"); the pod maps the id to its `Session`. It needs nothing
  from the client beyond the URL. (The spec's own advice for cross-call state is explicit handles
  passed as tool arguments; the URL keeps the tools identical instead.)
- Rejected alternative: a `workspace` parameter on every tool with `x-mcp-header`. It would change
  all 27 tool schemas and every agent prompt; the URL keeps the tools identical to stdio.

### Server mechanics

- **Keep the "no async runtime" style.** `crates/view` already shows a hardened `std` HTTP/1.1
  server (bounded heads, bodies, deadlines, connection caps). The HTTP transport reuses that code,
  moved into a shared crate rather than adding tokio/hyper; std keeps the binary small and the
  never-crash audit simple. **(corrected)** The crate cannot be L6: its users `bicraft-view` and
  `bicraft-mcp` are L6 and may only depend on strictly lower layers, so `bicraft-http` is **L0**
  (it depends on no workspace crate).
- **Concurrency.** Stage 1 serialized the calls of one workspace behind a mutex; different
  workspaces ran in parallel. **(done, `feat/concurrency`)** Read-only calls of one workspace now
  run side by side under a read lock and edits run alone, with optimistic concurrency for editors:
  see [Concurrency on one workspace](#concurrency-on-one-workspace).
- **Cancellation.** Add a per-request cancel flag (`Arc<AtomicBool>`) passed into `Session` and
  checked where the evaluator already checks `max_time`, in the render loop and in long saves. A
  closed response stream (2026-07-28) or `notifications/cancelled` (legacy, stdio) sets it.
  Lot 2 wired the evaluator only; everything a command does stops since 2026-12-29 (G1103).
- **Progress.** Long commands (open of a large PBIX, structural save, render) can stream
  `notifications/progress` on the SSE response; optional, stage 2.
- **Never crash.** The HTTP layer inherits the viewer's limits: request line and header caps,
  header count, body cap (the stdio 64 MiB line cap is too large for a network endpoint: 8 MiB
  default, configurable), read deadline, idle-connection timeout, per-workspace queue length (503
  beyond), per-IP connection cap. Every rejection path gets a regression test, as in `crates/view`.

### MCP over HTTP: what is implemented

Stage 1, lot 2 (2026-10-26, branch `feat/mcphttp`):

- **`crates/http` (`bicraft-http`, L0)**: the viewer's plumbing, moved without behaviour change
  (the viewer's tests are unchanged and green): bounded head (`Limits`: bytes, header count,
  target length, deadline), headers declared unique refused when repeated, `Content-Length` only
  (`Transfer-Encoding` → 411), `read_body` with its own deadline, bounded drain on close,
  loopback `Host` check, random tokens, an accept loop with a global and a per-address
  connection cap (`Connections`, 503 `busy` beyond; blocking since the load tests, woken to stop by
  a connection of its own: it used to poll every 15 ms), SSE helpers, `peer_closed` (peek without
  consuming).
- **`crates/mcp/src/http.rs` (`HttpServer`)**: `/w/<workspace-id>/mcp`, the id being a subfolder
  of the server root (1–64 of `[A-Za-z0-9._-]`, not starting with `.`; anything else 404). Checks,
  in order: `Host` (loopback names, or a configured list; 400 missing / 403 other), route (404),
  method (`POST`; anything else 405 `Allow: POST`; `Mcp-Session-Id` and `Last-Event-ID` are
  ignored), `Origin` against `allowed_origins` (403 with an id-less JSON-RPC error; agents send
  none), workspace folder (404, code `-31002`), `Content-Type: application/json` (415),
  `Content-Length` (411) ≤ `max_body_bytes` (8 MiB default, 413, refused before reading), `Accept`
  (406 when it lists neither JSON nor SSE), body within `body_deadline` (60 s), JSON parse (400
  `-32700`), one object (batches and other values 400 `-32600`; client responses 400). A
  notification gets 202 (a mirrored `Mcp-Method`, when sent, must agree). A request: `id` string
  or number, `params` an object (400 `-32602`); `initialize` → 400 `-32022` naming the served
  versions; mirrored headers (400 `-32020`, base64 sentinel decoded); `_meta` required fields (400
  `-32602`); header version = body version (`-32020`); version served (400 `-32022` with
  `{supported, requested}`). Methods: `server/discover`, `tools/list` (`ttlMs` 3 600 000,
  `cacheScope: "private"`), `tools/call`; others 404 `-32601`. Results carry `resultType:
  "complete"` and `_meta.serverInfo`. The tools are the stdio ones (`tool_definitions`,
  `call_tool`): no schema change, no `x-mcp-header`.
- **Replies**: `tools/call` answers with an SSE stream when the client accepts
  `text/event-stream` (head sent once the call holds its queue place, `:` comment keepalives every
  15 s, the response as one `data:` event, then close), plain JSON otherwise; discovery and the
  tool list are always JSON. Everything says `Connection: close` (one request per connection).
- **Workspaces**: one `Session` per workspace, created on first `tools/call` (at most 64 open:
  503), calls serialized behind its mutex (read-only calls side by side since `feat/concurrency`)
  with a queue of 8 running + waiting (503, code `-31001`, `Retry-After: 1`); different workspaces run in parallel, discovery and the tool list
  never wait. Application codes are outside the JSON-RPC reserved range, as the spec asks.
- **Cancellation**: while a call waits or runs, a watcher polls the socket (`peer_closed` every
  50 ms; SSE keepalive write failures too) and raises the request's `Arc<AtomicBool>`, which the
  engine holds during the call (`Session::set_cancel`); the work checks it wherever it checks the time a
  server gives it (`bicraft_env::deadline`) and fails with `cancelled by the client`. Nothing more is written
  for a cancelled request. Limits: a client that half-closes its sending side after the request
  is treated as gone, and its refresh or save is stopped like its question: the files and the session stay as they were
  (until 2026-12-29 only DAX and Power Query previews stopped early). BIcraft's own clients
  close a preview's connection when a newer one replaces it (G221, since 2026-12-22): the desktop
  app gives such a command a connection of its own, the browser app aborts its `fetch`.
- **`bicraft-cli serve --root DIR [--listen 127.0.0.1:7878] [--allow-network] [--allow-origin O]...
  [--max-body-bytes N] [--queue N] [auth flags]`**: binds loopback (127.0.0.1:7878 by default);
  a non-loopback `--listen` needs an authentication mode and `--public-url` or `--allow-host`
  (since the authentication lot, `docs/dev/auth.md`; `HttpServer::start` itself refuses a
  non-loopback address without `HttpConfig::auth` or under `HostPolicy::Loopback`). Every workspace session is in server mode (wired 2026-10-26, see
  below), so no extra flag is needed for the sandbox: the lot-2 `--insecure-local-only` flag is
  gone (an unknown argument now). Network access (the Databricks connector of `model.refresh`)
  is off unless `--allow-network` or `BICRAFT_SERVER_NETWORK=1`, and never reaches the machine that
  serves unless `--connect-near` names the address (docs/dev/server-mode.md, "Where the connectors
  connect"); an invalid
  `BICRAFT_SERVER_NETWORK` value refuses to start.
- **Sandbox wiring** (2026-10-26, branch `feat/wire`): `bicraft_mcp::http::new_session(dir,
  allow_network)` builds `Session::server(ServerConfig::new(dir)?.allow_network(..))` with the
  workspace folder as root (`HttpConfig::allow_network`, default off). A workspace folder must be
  the root's real direct child named exactly as the id (canonicalized; a link pointing at another
  workspace or outside the root, or another case spelling of an id, is 404). Over HTTP, `list_commands` and `tools/list`
  (`server_tool_definitions`) hide commands denied in server mode (`file.open_in_desktop`);
  calling one through `run_command` or `batch` returns the policy error. Tests in
  `crates/mcp/tests/http.rs`: absolute paths, `..`, link escapes, render `out`, batch, two
  workspaces isolated, workspace alias links, denied command hidden and refused, Databricks
  refresh with the network setting off (refused) and on. stdio and the CLI keep local sessions.
- **Tests** (Linux-first, all over real sockets): `crates/mcp/tests/http.rs` (discovery, list and
  call over JSON and SSE, 202, 405/404, every header mismatch, `_meta`, unsupported version,
  `initialize`, Origin 403, Host 400/403, 413/415/411/406, malformed bodies, mutated requests,
  queue full 503, cancellation of a minutes-long DAX query by closing the stream (JSON and SSE),
  two workspaces in parallel and one workspace in order), `crates/http/src/tests.rs` (parser fuzz
  over 20 000 mutated heads, caps, bodies, closed peers, accept loop), engine
  `a_raised_cancel_flag_stops_the_evaluation`, CLI `tests/serve.rs`.

- **Authentication** (2026-10-26, branch `feat/auth`, `docs/dev/auth.md`): new L0 crate
  `bicraft-auth` (OIDC bearer JWTs with discovery, cached JWKS and key rotation; trusted identity
  header from configured proxy ranges; SHA-256-hashed API tokens; the workspace ACL). The endpoint
  authenticates every request after the `Host` check and the route, before any workspace lookup:
  401 / 403 `insufficient_scope` / 400 with `WWW-Authenticate` (`resource_metadata`, `scope`),
  a closed workspace answers 404 like a missing one, and
  `/.well-known/oauth-protected-resource[/w/<id>/mcp]` serves the RFC 9728 metadata. `POST
  /oidc/backchannel-logout` takes a provider's signed logout token, when an issuer's entry asks for it
  ([auth.md](auth.md#the-viewer-in-a-browser)).

`notifications/progress` is told each second on the SSE stream of a request with a `progressToken` since 2026-12-29, with what is being done.
Upload/download, the probes, the SIGTERM drain and the idle close: "Operating `bicraft-cli serve`" below.

## Operating `bicraft-cli serve`

Stage 1, operations lot (2026-10-26, branch `feat/serveops`). Code: `crates/mcp/src/http/files.rs`
(files), `crates/mcp/src/http/ops.rs` (probes, drain, idle close), `crates/opc/src/extract.rs`
(archive walker), `apps/bicraft-cli/src/serve_cmd.rs` (flags, signals). Tests:
`crates/mcp/tests/http_ops.rs`, `apps/bicraft-cli/tests/serve.rs`.

### Files

Each workspace's folder is reachable at `/w/<id>/files/`, with the same `Host` check,
authentication, ACL (a closed workspace is 404 like a missing one), `Origin` allow-list and
connection caps as the MCP endpoint; a token for the workspace's MCP endpoint serves its files too.
Writing needs editor access (the only level stage 1 grants).

| Request | Answer |
|---|---|
| `GET /w/<id>/files/` (or a folder path) | 200 JSON `{path, entries: [{path, type, size, modified}], truncated}`: `type` is `file`, `dir`, `link` or `other`; recursive, sorted, at most 10 000 entries and 32 levels; links are listed, never followed; `.bicraft-tmp/` is hidden |
| `GET` / `HEAD /w/<id>/files/<file>` | 200, streamed in 64 KiB chunks; `Content-Type` by extension (`application/json` for `.json`/`.bim`/`.pbir`/`.pbism`/`.pbip`/`.platform`, text for `.tmdl`/`.csv`/`.m`/`.dax`, opaque bytes for `.pbix`/`.pbit`/`.abf`), `Content-Length`, `Content-Disposition: attachment` with an ASCII and an RFC 8187 UTF-8 name, `Content-Security-Policy: sandbox`, `Cache-Control: no-store` |
| `PUT /w/<id>/files/<file>` | 201 `{path, size, replaced: false, session_closed, merged}`, or 200 when replacing |
| `POST /w/<id>/files/[<folder>]` with `Content-Type: application/zip` | 201 `{path, files, dirs, bytes, replaced, session_closed, merged}`: the archive extracted into the folder (created when missing) |
| `DELETE /w/<id>/files/<path>` | 204; a non-empty folder needs `Depth: infinity` (409 otherwise); the workspace folder itself 405 |

Rules:

- **Paths.** The URL path is percent-decoded (a broken escape, invalid UTF-8 or a control
  character is 400) and resolved by the engine's sandbox (`docs/dev/server-mode.md`): absolute, drive,
  UNC/device, `..`, NUL (and on Windows streams and reserved names) 400; through a link leaving the
  workspace 403. The folder `.bicraft-tmp/` at the workspace root is reserved (404). A link in
  the last place of a write or a deletion is the entry itself: a deletion removes the link, an
  upload replaces it with a plain file; nothing is ever written or deleted through a link that
  leaves the workspace.
- **Streaming and atomicity.** `Content-Length` is required (411; no chunked bodies) and at most
  `--max-upload-bytes` (default 4 GiB, 413 from the head, before any byte is read). The body is
  copied chunk by chunk to `<workspace>/.bicraft-tmp/upload-<random>.part` (`create_new`), with a
  stall limit (30 s) and a deadline (2 h), synced, then renamed over the target (same volume): a
  reader sees the old file or the new one. A body cut short, a full volume (507) or a stopped
  server leaves no file behind (the temp file is removed; leftovers of a crash are removed at the
  next start and at shutdown).
- **No overwrite by default.** An existing target is 412 unless the request says
  `Overwrite: T` (WebDAV, RFC 4918 §10.6; `F` or absent: refuse); a folder in the way is 409. The
  check runs before the body is read and again at the final step.
- **Plain files only.** Files are created with `create_new`, folders with `create_dir_all`; no
  link of any kind is created.
- **Zipped projects.** A PBIP project is a folder tree; it can be uploaded file by file with `PUT`
  (parents are created) or as one archive with `POST` + `application/zip` (`PUT` never extracts,
  so a `.pbix`, itself a ZIP, is always stored as is). The archive is streamed to a temp file,
  then walked by `bicraft_opc::for_each_zip_entry`: at most 50 000 entries, plain files and
  folders only (symbolic links, devices, FIFOs and encrypted entries refused), names relative
  without `..`, root, drive, `:` or empty components (zip-slip), no two names equal ignoring ASCII
  case, decompressed bytes counted on the real stream (4 GiB per entry, 8 GiB in total, and an
  entry past 1 MiB may not expand more than 1000 times its compressed size: ZIP bombs stop early),
  CRC-32 checked. Entries are written to a staging folder under `.bicraft-tmp/` (each name
  resolved again by the sandbox), and only when the whole archive passed are the files moved into
  place. A refused archive (400, or 413 past a cap) writes nothing outside the staging folder,
  which is removed. The move itself is file by file (each file atomic, the set not).
- **Uploads and the open session.** The final step of an upload, an extraction or a deletion runs
  under one lock per workspace and the workspace's session lock, so it never interleaves with a
  tool call (it waits up to 30 s for a running call, then 503 `Retry-After: 5`). When it would
  replace or remove a file the session has open (the PBIX, `model.bim`, the `.pbip` file or a file
  inside the open project's item folders, or a folder holding one), the workspace's session or a
  browser tab's document view: a clean session is closed (`session_closed: true`) and the next
  tool call reopens the file, now the new bytes (a deleted file is not reopened). A session with
  **unsaved changes merges**: the upload becomes its base and its edits replay on top from its
  recovery journal, stopping at the first that fails; the answer's `merged` reports how far each
  got, and edits that did not apply stay offered for recovery ([recovery.md](../dev/recovery.md),
  "Rebasing onto a new file"). **409** when it cannot merge (no `--recovery-dir`, a journal
  holding a recovery copy), with `X-Bicraft-Merge: F`, and for a deletion: save the changes, or
  reopen the file to discard them. Other files of the workspace can be written while a model is
  open. Downloads do not take the lock: they stream the file as it is on disk (a session's
  unsaved changes are not in it).

### Probes

`GET /healthz` and `GET /readyz` (also `HEAD`; other methods 405) are answered before the `Host`
check (the kubelet sends the pod address) and without authentication. The body is `ok`, or the
reason of a 503 (`draining`, `memory`, `stopping`): never a workspace name or count.

- `/healthz` (liveness): 200 while the accept loop dispatches connections. Under the connection
  cap the accept thread answers 503 `busy` to every new connection, probes included: give the
  liveness probe a `failureThreshold` that tolerates short bursts.
- `/readyz` (readiness): 503 from the moment a drain starts; with `--ready-memory-percent P`, also
  while BIcraft's reserved memory is above P % of `BICRAFT_MEMORY_LIMIT` (no limit: never).

### Graceful shutdown

`bicraft-cli serve` installs a handler with the `ctrlc` crate (3.5, MIT OR Apache-2.0; its signal and
console calls are the crate's own, BIcraft's crates keep `unsafe_code = "forbid"`): SIGTERM,
SIGINT and SIGHUP on Unix, Ctrl+C and Ctrl+Break on Windows. The first signal starts
`HttpServer::drain(grace)`; a second one exits at once (code 130). On Windows, closing the console
window ends the process as soon as the handler returns: there is no time to drain (Windows is a
development platform here; deployments are Linux).

The drain, in order:

1. `/readyz` answers 503 and every new request 503 with `Retry-After: 5` (a JSON-RPC error
   `-31004` on the MCP endpoint, `{"error": …}` on the file routes). The listener stays open
   during the grace period so late requests get a clear 503 rather than a refused connection.
2. Running requests (tool calls, uploads, downloads) get `--shutdown-grace` seconds (default 30;
   set `terminationGracePeriodSeconds` a few seconds above it).
3. Past the grace period, every running tool call's cancel flag is raised (the engine stops what it does at its next work check; a refresh or a save leaves the file as it was)
   and uploads and
   downloads stop between chunks; the drain waits up to 5 s more.
4. The listener closes; every workspace session is dropped **without saving**: a session holding
   unsaved changes is reported by name (workspace ids are the operator's folder names), never
   written. Dropping a session deletes its spill files. The upload temp folders are removed.
5. Exit code **0** when every request finished in time and nothing unsaved was discarded, **3**
   otherwise; one line on stderr says what happened.

### Idle close

With `--idle-timeout SECS` (off by default; in the one-pod-per-model topology the pod itself is
what scales to zero), a workspace session unused for that long (no tool call running or waiting)
is dropped, which frees its decoded columns, caches and aggregations. The file it had open is
remembered (path, `data_root`, `cache_abf` relative to the workspace, UI language, culture, as-of
date), and the next tool call reopens it before running (`file.open`; aggregations rebuild in the
background). The viewer's interaction state and the undo history are not kept. **A session with
unsaved changes is never closed for idleness**: it stays open, the server logs it once, and it is
closed without saving at shutdown. If the remembered file was deleted meanwhile, the next session
starts empty and the call reports what it finds.

### Concurrency on one workspace

Added with `feat/concurrency` (2026-10-28). Before, every call of a workspace waited for the one
before it, so a 10 s DAX query blocked everyone, readers on the clean editor session included.

**Reads run side by side, edits alone.** The workspace's session sits behind a read-write lock
(`crates/mcp/src/http/rwgate.rs`):

- A call is a **read** when it runs one command whose server policy is read-only
  (`docs/dev/auth.md`, "Roles": `Effect::ReadOnly`) and names none of the parameters that make it
  write (`report.render {out}`, `dax.memory {budget}`, `dax.aggregations {enabled}`, …) or swap
  session fields for its duration (`cache_abf`); `list_commands` too. Viewer reads (snapshots,
  interactions on private views) and readers' calls on the clean editor session or on a read-only
  copy are reads. Everything else (`batch`, every editing command, `file.open`, a pending lazy
  reopen) is a **write**.
- Up to `--max-concurrent-reads` reads (default 4; Helm `server.maxConcurrentReads`) run at once
  on one session; more wait in the queue (`--queue`, 8 running + waiting, as before). The queue
  counts tool calls only: viewer reads wait at the session's lock without taking a place (before
  the load tests, waiting viewer reads filled it and agents got 503 while one tool call ran;
  [Load tests](#load-tests)).
- Waiting reads stand **in line** (2026-12-24): in the order they came, those of a caller who has fewer reads
  running first; one caller's reads never take every place, one is left to the others. A viewer's read that finds
  `--max-waiting-reads` (64) before it is refused at once (503, `Retry-After`), and one whose reader left
  gives its place up ([Many readers](#many-readers)).
- **That order was looked at again** on 2026-12-25, for sixteen callers who never pause: worked out from the
  measured times of thirty questions, not tried on a server, letting the short ones go first always makes the
  95th percentile and the longest wait longer, and shortens the median little unless hardly bounded. It stays the order of arrival.
- A write waits for the running reads and then runs alone. **Writers do not starve**: a waiting
  write stops new reads from entering (writer-preferring gate, not the platform's lock, whose
  fairness is unspecified); the reads behind it see its change.
- **A long question holds neither a command nor those behind it** (2026-12-29,
  [G1066](gaps-done.md#g1066-a-long-question-beside-an-editors-command-what-is-left-2026-12-29-closed-2026-12-31)). A command
  that has waited 250 ms asks the readers' questions that run to give it the session: they stop, and begin again on the
  read-only copy of the saved file, once, whatever the editors do then. Readers who come while a command waits read
  that copy at once. Such a question takes longer by the time it had already run, and its `timeout_ms` counts from its
  second beginning. What runs for an editor and a page being drawn are not asked: the command waits for them, the readers
  do not. A command or a read whose client closed its connection leaves the line.
- Local `bicraft-cli mcp` (stdio) and the CLI are unchanged: one call at a time, `Session::execute`.

**In the engine.** Read-only commands have a second entry point, `Session::execute_shared(&self)`
(`crates/engine/src/shared.rs`): a table gives each read-only command a function taking
`&Session`, so the compiler proves it cannot change the session (a test checks the table against
the server policy). What such a run still updates is synchronized on its own:

- **The cancel flag** is per call (`call_scope.rs`, seen by `Session::is_cancelled`): closing one
  request's stream stops that query only.
- **`report.render {ui_language, culture, as_of}`** used to swap the session's fields for the
  render; the overrides now live on the calling thread for the call.
- **The preview caches** (decoded columns, storage-engine caches, aggregations, memory accounting)
  live in one state that an evaluation holds while it runs. A second evaluation that finds it busy
  **forks** (`preview_fork.rs`): a private state seeded from what the busy one published (the
  opened backup, bicraft's data snapshot, the model registry, weak references to the decoded
  columns and to the code maps of the relationships, the memory settings). It never opens a backup or
  reads a data snapshot itself: when the
  seed does not fit the session's revision and data, it waits for the main state (as before). At
  the end, the columns, code maps and literal tables it made go back to the main state, only for the same
  revision and data generation and only where the main state has nothing (else they are dropped).
  Until 2026-12-25 each fork made the code maps of the relationships again, a look at every key of a dimension
  for each question ([G836](gaps-done.md#g836-several-evaluations-at-once-what-is-left-2026-12-25-closed-2027-01-01)).
- **What the storage engine keeps** (grouped scans, lookup tables, distinct values) is lent to the forks
  (2026-12-25, `preview_eval_lent.rs`): shared, not copied, from the first time two evaluations of a session meet.
  What a fork adds goes back with the rest, so a scan is made once for everybody. `dax.clear_cache`, a change of the
  model or the data and a shortage of memory end the loan. A question with tables or columns of its own keeps nothing,
  as when it is alone.
- **The aggregations.** Forks answer from a read-only snapshot of the
  report-derived aggregations the main state built (the same plans and tables, published with the
  seed for its revision and data; a model or data change drops them as before). The aggregation
  hits a fork counts and the facts it wished aggregations for go back to the main state, whose
  caller starts the background builds.
- **The visuals' answers** (2026-12-24, `crates/engine/src/preview_answers.rs`) are not in that state: one store
  a session, each answer under whose rows it was computed from and what it depends on (the data, the model, the
  visual, its filters, the day). A page whose answers are known is given without the evaluation state, whatever
  runs on it; a question another caller is evaluating is waited for, not evaluated twice; an evaluation
  its caller left keeps nothing.
- **A short wait before forking.** An evaluation that finds the main state busy waits up to 50 ms
  for it (woken when it is released) before it forks, which costs more than a warm query takes. An
  evaluation that has held it for 10 ms is a long one, which is not waited for: the others fork
  at once.
- **Made once** (`preview_making.rs`, 2026-12-28). A stored column, the columns of the rows a role keeps, the codes
  of a relationship and a grouped scan that several evaluations need at the same moment are made by the first; the
  others wait for it and take the same one. What was made stays listed weakly, for those who need it before it has come
  back to the state they start from. What roles keep is shared under the same rows only. Each kind has a level, and an
  evaluation that makes something waits only for kinds of a lower level, so none waits for one that waits for it. When
  the maker fails, panics or leaves, one of those who wait makes it; whoever waits stops when its own caller leaves, or
  when the question served first lacks memory: its maker may wait for the room of whoever waits (2026-12-29, G1154).
- **Readers of one role** evaluate beside one another too (2026-12-28), on forks of the state that holds their rows,
  as readers without a role do. A fork whose question read who its caller is gives nothing back, and that caller has a
  state of their own from then on.
- **Memory.** Each evaluation has its own query budget (`BICRAFT_QUERY_BUDGET`, `dax.memory
  {query_budget}`), every reservation goes to the one process pool, so `BICRAFT_MEMORY_LIMIT`
  holds across all of them. The seed holds no column alive (weak references), so the session's
  memory budget can still evict any column no query holds; a fork's own columns count against
  the budget within the fork, and the main state enforces it again when it takes them over (in
  between, a session may hold up to its budget once per running fork). Background aggregation
  jobs wait until no evaluation of the session runs.

**Optimistic concurrency for editors.** Every `tools/call` result of the server carries the
session's revision after the call in `_meta` (`"io.bicraft/revision"`); `run_command
{command: "session.revision"}` reads it cheaply (with the unsaved-changes flags). The revision
goes up by one after every call that may have changed the session and never repeats for a
workspace: a new session starts above the last one's revision and above the wall clock in
milliseconds, so a revision read before an idle close, an upload over the open file or a restart
never matches. `run_command` and `batch` take an optional `expected_revision` (in their schemas):

- equal to the session's revision: the call runs (a `batch` checks it once, before its first step,
  under the same exclusive lock);
- different: a tool error with `code: "revision_conflict"`, `expected_revision`,
  `current_revision` and the current revision in the message; **nothing runs**
  (`bicraft_revision_conflicts_total` counts them);
- absent: as before, **the last writer wins**.

Convenience tools (`add_measure`, …) take no precondition: use `run_command` or `batch`. Readers
cannot pass one (they change nothing; refused). Over stdio the argument works too, without the
`_meta` revision (use `session.revision`).

**Two editors on one report** (2026-12-24, [G542](gaps-done.md#g542-two-people-on-one-report-for-a-day-2026-12-24-closed-2027-01-01)).
The editors of a workspace share its session: each one's change shows on the other's page at once, and
the server knows whose each step is.

- **Undo and redo are each one's own**, and what they cannot take back without undoing or breaking the
  other's work is refused with the reason ([mcp.md](mcp.md#undo-redo-and-atomic-batches)). The buttons are
  enabled for the editor who has something to undo.
- **Nothing is replaced unseen.** A formula or a query edited while the other changed it is refused once,
  with the choice of replacing it. Opening another file is refused while the other has unsaved edits. A
  value set at once (a title, a position, a format) is the last one's, as both see.
- **The network.** A page that lost it says so, reconnects by itself and comes to the session as it is.
  When only the answer to a change was lost, the page says that the change may have been made.
- **A restart** (with `--recovery-dir`): the pages ask to be loaded again; the workspace has no file open,
  and whoever opens it is offered the unsaved edits of both, each still undone by its author.
- **Readers** see saved states only, whole.
- A **document tab** (Open > Browse) is a session of its own: two people with tabs on one file do not see
  each other, and the second to save is refused with `file_conflict` ([mcp.md](mcp.md#document-views-bicraft-cli-serve)).

Tests: `crates/engine/tests/model/two_editors_tests.rs` (random days at the command level, every undo
checked value by value; `BICRAFT_EDITOR_DAYS=600` runs more), `crates/mcp/tests/http_viewer/editors.rs` (over
HTTP, both at once, five readers), and `two_editors_for_a_day` in seven browsers
([checks.md](../dev/checks.md#the-browser-tests)).

**Metrics.** `bicraft_concurrent_reads` (gauge), `bicraft_write_lock_wait_seconds` (histogram:
how long a write waited for running reads), `bicraft_revision_conflicts_total` (counter).

**Measured**: `docs/history/benchmarks-log.md`, "Concurrency on one workspace" (`cargo xtask
concurrency-bench`). On 10 M rows, a short read 20 ms after a 1.6 s query answers in 64–94 ms
instead of 1.6 s. A separate fix removed a ~60 ms floor from every HTTP tool call: the
request's connection watcher is no longer joined.

### Load tests

Added 2026-12-11 (`feat/serve-load`, stage 3). `cargo xtask load --bin BICRAFT [--clients
1,8,32,128] [--duration SECS] [--mix KIND=W,…] [--server-arg ARG]… [--json OUT]`
(`xtask/src/load.rs`) starts a fresh `bicraft-cli serve` for each client count, on a temporary
root whose one workspace holds a copy of the layout oracle's `visuals` project (our own synthetic
model and report, `crates/engine/tests/fixtures/layout-oracle/visuals/legacy`: two small tables,
three pages of slicers, cards and charts). It makes one API token per client (`serve token
create`, granted by role), opens the project, and runs N client threads for a fixed time after a
warm-up. Each client opens a viewer page of its own, then cycles through a weighted mix (default
`state=3,interact=1,visual=2,dax=2,list=1`): the viewer's snapshot (`GET …/view/api/state`, every
visual of its page queried), a slicer toggle (`POST …/view/api/interact`), one visual's query
(`run_command visual.export_data`), a DAX query (`evaluate_dax_query`) and `tools/list`. A 503 or
429 is counted and the client waits as `Retry-After` says, at most 1 s, as a polite client would.
It reports successful requests a second, latency percentiles of the successful requests (all, and
per kind), errors by status (a 503 says which cap answered), the server's memory once the project
is open and its peak (`VmHWM`), its peak thread count, and the cores the server and the generator
used (from `/proc`, Linux).

**Measured** on a 4-core test machine (Linux, 13 GB; the generator and the server on the same
machine over loopback; release build, default caps; 30 s per tier after 3 s of warm-up). These
are BIcraft's own numbers, measured; latencies are those of successful requests.

| Clients | Build | OK requests/s | p50 | p95 | p99 | 503 | Server cores | Peak memory | Peak threads |
|---|---|---|---|---|---|---|---|---|---|
| 1 | before | 50.1 | 15.5 ms | 36.8 ms | 39.3 ms | 0 | not measured | 62 MiB | 7 |
| 1 | after | 140.4 | 1.3 ms | 24.8 ms | 26.4 ms | 0 | 0.98 | 61 MiB | 10 |
| 1 | after, rerun | 149.1 | 1.2 ms | 24.7 ms | 26.6 ms | 0 | 0.98 | 57 MiB | 8 |
| 1 | snapshots kept | 559.4 | 0.7 ms | 7.6 ms | 14.8 ms | 0 | 0.93 | 61 MiB | 8 |
| 8 | before | 339.8 | 17.9 ms | 51.4 ms | 68.1 ms | 0 | not measured | 85 MiB | 19 |
| 8 | after | 524.8 | 9.4 ms | 39.5 ms | 50.9 ms | 0 | 3.45 | 88 MiB | 22 |
| 8 | after, rerun | 533.7 | 9.0 ms | 38.9 ms | 48.2 ms | 0 | 3.52 | 86 MiB | 24 |
| 8 | snapshots kept | 1,552.8 | 3.2 ms | 18.0 ms | 24.5 ms | 0 | 2.96 | 94 MiB | 24 |
| 32 | before | 340.1 | 19.9 ms | 73.2 ms | 104.5 ms | 649 (queue) | not measured | 110 MiB | 26 |
| 32 | after | 515.7 | 28.6 ms | 83.4 ms | 123.4 ms | 441 (queue) | 3.46 | 120 MiB | 41 |
| 32 | after, rerun | 514.7 | 27.9 ms | 85.0 ms | 124.3 ms | 447 (queue) | 3.46 | 118 MiB | 40 |
| 32 | snapshots kept | 1,619.6 | 7.2 ms | 29.7 ms | 42.7 ms | 456 (queue) | 3.06 | 128 MiB | 48 |
| 128 | before | 395.3 | 26.4 ms | 98.5 ms | 171.9 ms | 3,371 (queue) | not measured | 126 MiB | 41 |
| 128 | after | 426.4 | 43.4 ms | 170.6 ms | 264.9 ms | 2,707 (queue), 429 (connections) | 3.37 | 146 MiB | 51 |

At one client, after the fixes: a snapshot 18.5 ms (p50), a slicer toggle 0.8 ms, a visual's
query 1.0 ms, a DAX query 0.8 ms, `tools/list` 3.3 ms. From 32 clients on, the "after" latencies
are higher than "before" because tool calls the old queue refused now wait and succeed (see 3).
"Snapshots kept" (`perf/viewer-snapshot`, measured the same evening, with "after, rerun", the
previous build run again for comparison; 128 clients not rerun): a snapshot 0.6 ms (p50) instead
of 14.6 ms at one client, 3.5 ms instead of 29.6 ms at 8 clients, 10.6 ms instead of 43.5 ms at
32; three times the requests a second from 8 clients on, the server below its 4 cores (see 2).

What breaks or degrades first, in order:

1. **Every request waited for the accept loop (fixed).** `bicraft_http::accept_loop` polled a
   non-blocking listener and slept 15 ms when it found no connection. Every request has a
   connection of its own, so each one waited up to 15 ms before it was read; a client sending one
   request after another waited almost the whole 15 ms each time (`tools/list`, a 1 ms call, took
   18 ms). The accept now blocks, and a waker thread ends it with a connection of its own when the
   server stops. One client: 140 requests a second instead of 50, tool calls 1 ms instead of 15.
   The viewer, the metrics listener and the controller's gateway share the loop. Test
   `sequential_connections_do_not_wait_for_an_accept_poll` (`crates/http`).
2. **CPU, from 8 clients: the viewer's snapshot (made cheaper).** The server used about 3.45 of
   the 4 cores from 8 clients on; throughput stayed near 520 requests a second and latency grew
   with the clients. The viewer's snapshot took most of it: at one client the snapshots (a third
   of the requests) accounted for about 26 of the server's 29 CPU seconds (their count times
   their latency, estimated). Timing spans in a build of the server (`perf` is not open to users
   on the test machine), at one client, per snapshot (measured): the report's validation 5.4 ms
   (the PBIR schema check writes and re-validates every document), the model's validation
   1.3 ms, the report's JSON 3.1 ms, the visuals' data 0.7 ms (already from the result cache),
   the rest of the snapshot 1.9 ms, path scrubbing and serialization 0.5 ms; 14.3 ms in all. Two
   caches now, neither changing what a snapshot says:
   - **The view's snapshot is kept** (`viewer.rs`, `KeptSnapshots`): serialized, by view, under
     the session's [`snapshot_stamp`](../../crates/engine/src/snapshot.rs) (which session, its
     revision, the order of its last command, the day of the visuals' clock), the view's
     interaction count and how the view reads the session. A request whose key holds is answered
     from those bytes, with the session's last command put in fresh (the one part a read-only
     call changes, so a DAX query beside the viewers does not discard their snapshots). Not kept:
     a snapshot with visuals still waiting for their data, and none while the Performance
     analyzer records, a Refresh visuals waits, the report is paused (it shows what the result
     cache holds) or a render overrides the language, culture, time or key influencers. At most
     16 MiB per workspace, least recently used first. `bicraft_viewer_snapshots_total{source}`
     counts built and kept answers. Test `an_unchanged_view_is_answered_from_its_kept_snapshot`
     (`crates/mcp`, `http_viewer.rs`).
   - **The validations are kept** by the session for its revision and last command
     (`snapshot.rs`, `validations`), so a snapshot built after a slicer click skips them. Test
     `kept_validations_and_the_stamp_follow_every_change` (`crates/engine`).

   The view's snapshot is still built after its own interactions (they change what it shows),
   at about 7.5 ms here instead of 14.3 (estimated from the spans).
3. **Waiting viewer reads filled the tool-call queue (fixed).** Viewer reads counted in the
   workspace's queue (`--queue`, 8 tool calls running or waiting) without ever being refused by
   it, so a few viewers waiting at the session's lock made tool calls fail with 503 while one tool
   call ran. The queue now counts tool calls only; viewer reads still count for the idle close.
   Test `waiting_viewer_reads_leave_the_tool_call_queue_to_tool_calls` (`crates/mcp`,
   `http_viewer.rs`). At 32 clients, 441 refusals instead of 711 with the same build otherwise.
4. **The workspace queue sheds tool calls under saturation.** With the CPU saturated, the queue
   refuses 7 % of the tool calls at 32 clients and 43 % at 128 (503, `Retry-After: 1`). With
   `--queue 64` the refusals go, but latency doubles (32 clients: p50 42.7 ms, p95 161.5 ms against
   28.6 and 83.4 ms) for no more throughput (500 requests a second): **the default of 8 stays**.
5. **The per-address connection cap (32).** Every client of the test comes from 127.0.0.1, as every
   request does behind an ingress or the controller's gateway. At 128 clients the cap refuses
   connections (503 `busy` from the accept thread, and a few clients still sending their body see
   the connection closed); with viewer traffic only, 2,901 of 10,694 requests (27 %). Neither cap
   could be set: `--max-connections` and `--max-connections-per-address` now can (defaults
   unchanged, 128 and 32; [Flags](#flags)). Raising them trades refusals for waiting: the same
   viewer run with both at 256 refuses nothing, but answers 214 requests a second instead of 257,
   with p50 412 ms and p95 1.76 s instead of 87 ms and 0.33 s (139 threads). Behind a proxy, raise
   the per-address cap only as far as the proxy itself limits the load, and keep the defaults
   otherwise.
6. **Memory and threads stay small at this size.** 56 MiB with the project open, 146 MiB at most
   with 128 clients (about 0.7 MiB a client: its private view and its connection's thread), 51
   threads at most (one per open connection, one watcher per running tool call). No lock held
   across an evaluation showed: at 8 clients tool calls answer in 4.7 ms (p50) beside the
   snapshots. A model this small says nothing about memory per session at 100 M rows.

Left: load at 100 M rows per pod, memory-limit tuning and the allocator comparison (the stage 3
item, [Staged plan](#staged-plan)); a run with the generator on another machine (here it used 0.2
of a core, 0.56 with kept snapshots). The Helm chart sets the two connection flags
(`server.maxConnections`, `server.maxConnectionsPerAddress`, docs/dev/kubernetes.md; defaults
unchanged).

### Many readers

Added 2026-12-24 (branch `claude/many-readers`, G162, G271). `cargo xtask readers gen --rows N --out DIR
--bin BICRAFT` makes the engine bench's star schema with a report of four pages (cards, charts, a table of
1,000 products, a table of 190,000 customers, a matrix, two slicers a page) and four model roles;
`cargo xtask readers run --bin BICRAFT --data DIR/readers.pbix [--readers 1,10,50] [--slow DAX]`
(`xtask/src/readers.rs`) starts a fresh `bicraft-cli serve` for each count and plays that many readers, each
with an API token of its own, its event stream open and a pause of about a second between two steps: open the
report, change page, click slicers, scroll the table, export it, leave. One visit in five vanishes in the middle
of a request. Half the readers see every row, three in ten one region through a role, two in ten their own
region through `USERPRINCIPALNAME()`. A step is timed from the click until every visual of the page shown has
its data. Every answer is then compared with the one a reader alone gets, on a fresh server, for the same steps
under the same roles.

**Measured** on a 4-core test machine (Linux, 15 GB, the glibc release build; the generator on the same machine,
over loopback; 1,900,000 rows, 20 s per run). These are BIcraft's own numbers. "Before" is the server as it was;
`--max-connections` and `--max-connections-per-address` are 256 in both, as the old one could not hold 50 readers
from one address without.

| Readers | Build | Steps | p50 | p95 | Longest | Peak memory | Threads | Server cores |
|---|---|---|---|---|---|---|---|---|
| 1 | before | 16 (15 s) | 12 ms | 62 ms | 62 ms | 149 MiB | 11 | 0.03 |
| 1 | after | 21 | 12 ms | 142 ms | 203 ms | 222 MiB | 12 | 0.07 |
| 10 | before | 148 (15 s) | 14 ms | 276 ms | 483 ms | 687 MiB | 27 | 0.54 |
| 10 | after | 200 | 12 ms | 194 ms | 390 ms | 474 MiB | 26 | 0.40 |
| 50 | before | 383 | 1,436 ms | 4,140 ms | 8,117 ms | 1,998 MiB | 109 | 3.40 |
| 50 | after | 982 | 12 ms | 322 ms | 1,156 ms | 1,148 MiB | 88 | 1.27 |
| 50, each a visit of its own (`--visits 64`) | before | 389 | 1,386 ms | 4,100 ms | 6,493 ms | 2,022 MiB | 107 | 3.37 |
| 50, each a visit of its own (`--visits 64`) | after | 1,011 | 12 ms | 216 ms | 872 ms | 1,310 MiB | 90 | 1.37 |
| 100, default flags | after | 2,000 | 11 ms | 182 ms | 2,021 ms | 1,362 MiB | 106 | 1.55 |
| 10 and a slow query | before | 154 | 255 ms | 808 ms | 1,517 ms | 1,205 MiB | 31 | 2.40 |
| 10 and a slow query | after | 198 | 12 ms | 215 ms | 571 ms | 715 MiB | 29 | 1.40 |
| 50 and a slow query | before | 226 | 3,210 ms | 7,688 ms | 10,263 ms | 2,012 MiB | 118 | 3.22 |
| 50 and a slow query | after | 959 | 14 ms | 407 ms | 1,432 ms | 1,290 MiB | 91 | 2.09 |

A lone reader's two rows are too few steps to compare (another visit, other roles). The slow query is a `SUMX`
over every sale that an editor's token asks again as soon as it ends, 2.1 to 4.4 s each time, before and after. With
a server just started, the first opening costs the most: the p95 of "open" is 0.5 to 1.1 s, a page already read by
somebody about 10 ms.
Every answer of a run of 738 steps by 50 readers was the one a reader alone gets.

**Beside 0.15.2** (2026-12-29, branch `claude/many-readers-016`, the code of 0.16.0 with `claude/many-readers-plan` whole; two release builds by turns, three runs of 20 s each, 4 threads, 5 M rows, half the readers under roles,
each reader a visit of its own, a pause of 0.3 s, each server in an empty home; milliseconds: medians of the runs for the median and the 95th percentile, the worst of all runs):

| All the steps of | 0.15.2: p50, p95, worst | Now: p50, p95, worst |
|---|---:|---:|
| one reader | 12, 162, 353 | 11, 155, 295 |
| ten readers | 11, 91, 381 | 12, 91, 392 |
| forty readers | 45, 384, 1,604 | 35, 335, 1,596 |
| forty readers without a role | 9.0, 198, 1,441 | 7.8, 111, 1,311 |
| forty readers of a project refreshed by the server (2 M rows) | 8.9, 65, 264 | 9.6, 42, 342 |

| Forty readers, some under roles | 0.15.2: p50, p95, worst | Now: p50, p95, worst |
|---|---:|---:|
| the report opened | 26, 189, 1,023 | 26, 190, 1,021 |
| a page | 35, 337, 1,604 | 28, 181, 1,169 |
| a slicer | 54, 414, 1,441 | 43, 374, 1,596 |
| a table scrolled | 69, 269, 404 | 43, 201, 345 |
| an export | 99, 524, 1,315 | 42, 503, 1,433 |

While one of them asks the same long question again and again (3 s in 0.15.2; 0.8 to 1.2 s now, on three processors where it took less than two; on the project a longer one, 21 s then, 5 to 7 now):

| All the steps of | 0.15.2: p50, p95, worst | Now: p50, p95, worst |
|---|---:|---:|
| ten readers | 10, 80, 362 | 15, 125, 455 |
| forty readers | 60, 394, 3,973 | 65, 428, 1,956 |
| ten readers, the question under a role that others hold | 8.8, 75, 21,877 | 16, 117, 382 |
| forty readers, the same | 20, 2,460, 10,814 | 67, 394, 1,937 |
| ten readers of the project | 21,941, 22,164, 23,226 | 18, 90, 415 |
| forty readers of the project | 19,593, 22,193, 22,563 | 55, 325, 3,016 |

A longer question thus delays the others a little more than in 0.15.2, by the processors it takes, and nobody stands behind it any more. The server just started, on 8 M rows: its first question 45 → 47 ms, under a role on a table of stores 96 → 89, under one on the sales themselves 117 → 107; its first page 167 → 160, 244 → 258 and 290 → 276.
0.15.2 kept sums in the cache folder of the server's user from one start to the next, which this version does in the folder `BICRAFT_AGG_CACHE` names alone: with such sums there, its slicers took 83 ms at the 95th percentile. Name one for a server that starts often.

**In the container image, and through a proxy** (2026-12-31, 4 cores, 1.9 M rows, 40 readers each on a visit of its own, half of them under roles, a pause of about a second, three runs of 20 s by turns; builds without link-time optimisation,
lightly optimised, so compare the rows with each other and not with the tables above; the generator on the same machine; medians of the runs, the worst of all):

| Server | p50 | p95 | Worst | Peak memory | Server cores |
|---|---:|---:|---:|---:|---:|
| the glibc build | 10.2 ms | 54 ms | 289 ms | 1,174 MiB | 0.92 |
| the static (musl) build of the image, on the machine | 13.4 ms | 63 ms | 333 ms | 1,167 MiB | 1.07 |
| the same in its container | 13.3 ms | 60 ms | 328 ms | 1,145 MiB (the container's) | not read |
| the glibc build behind nginx, without buffering | 11.0 ms | 54 ms | 307 ms | 1,178 MiB | 0.91 |

The container costs nothing one can see, and nginx a millisecond. The static build takes 3 ms more a step: both have the same allocator (mimalloc), so musl's own lock is not the cause; which of its functions is was not looked for.
Behind nginx and in the container, 30 readers got the answers a reader alone gets, 626 steps of 626. **A pod's memory**: the image under a limit of 448 MiB in a container of 928, what the chart gives, served 50 readers and an editor's heavy query for
30 s with 652 MiB at most, and was not stopped.

**Edited and refreshed meanwhile**: `cargo xtask readers mixed --bin BICRAFT --out DIR [--duration 3600]` plays readers of five reports, two of them projects, under four roles, while an editor changes a measure and a role, saves, takes
edits back and refreshes other rows. Each answer is judged by what a reader alone gets, on a server just started, from one of the states that the report had while it was asked; whatever a reader held to a role receives, refusals included,
is searched for the names its role hides. Fifty readers for an hour (2026-12-29), 893 changes meanwhile and 6,119 readers who left before their answer: 182,002 answers judged, none unlike the one given alone, no hidden name, no request refused or failed; the longest step 2.4 s on a machine busy with builds and tests; the memory level (0.85 to 1.06 GB, medians of ten minutes). A minute more, judged by 0.15.2 (`--judge-bin`): 3,169 answers, all the same.

**What made them wait, in order, and what the server does now.**

1. **Open pages took their address's connections.** Each page holds an event stream, and an address could have 32
   connections: 32 pages open from one address, a proxy's for instance, and nothing else was answered, not even an
   agent's call. A stream now counts for its reader (32 each), and in the total.
2. **The same question was evaluated for each reader.** A visual's answer is kept for all the callers who see the
   same rows (`crates/engine/src/preview_answers.rs`), evaluated once when several ask at the same time, and given
   while another evaluation runs. It is kept under the caller's roles, compared whole: never given under others.
   Readers of a role whose filter reads the user name share when it keeps exactly the same rows for them. An
   evaluation that reads `USERPRINCIPALNAME()`, `USERNAME()` or `CUSTOMDATA()` answers its caller alone.
3. **A filtered state was built again and again.** Eight were kept, one for each user of a role: 171 built for 50
   readers in 20 s. Now 32 are kept, one for each set of rows: 8 built.
4. **Every page was evaluated before the first was sent.** The page shown comes first, the others and the
   file's checks when the page's event stream asks again.
5. **A reader who left kept their place.** Their evaluation stops, a role's filter included, and their place in the
   line is given up. Nothing of an evaluation stopped halfway is kept.

While a refresh runs, readers get the last saved data at once: one already waiting leaves the line when the
refresh starts, and has kept its place in it until then.

**At the limits.** One caller's reads never take every place of `--max-concurrent-reads`; those of a caller with
fewer running go first. Past `--max-waiting-reads` in line, a read is refused at once (503, `Retry-After`, "too
many readers are waiting for this report; try again in a moment"), and the page asks again: 100 readers of 64
different visits with a line of 8 were refused 168 times in 15 s, their median step 22 ms, the longest 6.1 s.
Past a connection cap the answer is 503 "busy: too many connections, try again in a moment": 50 readers
who all arrive in the same second from one address meet it 3 to 10 times with the default flags, 100 readers 60
times, and wait a second. A reader who closes only the sending half of a connection is taken for gone.

Advice for whoever runs the server, from these measures:

- **Connections.** An open page holds one connection and one thread for as long as it is open, and all of them
  together at most half of `--max-connections`: plan twice as many connections as pages open at once, 128 for
  up to 64 pages. Behind a proxy every request has the proxy's address: give `--max-connections-per-address` about
  as many as the pages open at once, or those who arrive together wait a second.
- **Reads at once.** `--max-concurrent-reads` near the number of cores: more only shares the same cores between
  more evaluations. `bicraft_viewer_reads_waiting` above 0 most of the time says that readers wait: more cores,
  or a second server, before a longer line.
- **Roles.** A role that names its rows (`[Region] = "West"`), or a filter on the user name that gives many readers
  the same rows, costs one state for all of them. A **measure** that reads the user name gives every reader
  a state and answers of its own: put the user in the role's filter, not in measures.
- **Memory.** Count the model decoded, one filtered copy of the columns used for each set of rows the roles give
  (here 42 MiB each; 32 at most, a quarter of the budget), at most 256 MiB of answers (27 MiB here) and
  256 MiB of scrolled tables (or a larger one alone, up to 1 GiB). The rest is memory the C library keeps for each thread: `MALLOC_ARENA_MAX=8` in the
  server's environment brought 50 readers from 1,148 to 778 MiB at the same speed (glibc builds; the container
  image uses musl, not measured). `dax.memory` says what a session holds.
- **Once nobody asks** for a second, the server gives back to the system what the questions have freed (2026-12-29, Linux,
  [G1067](gaps-done.md#g1067-a-server-nobody-asks-goes-on-holding-what-its-questions-freed-2026-12-29-closed-2026-12-29)):
  each worker's thread is asked for its own, and the allocator may split the system's 2 MiB pages, which it otherwise
  gives back only when wholly free. `MIMALLOC_ALLOW_THP`, when set, stands.
- **Slow queries.** One caller never takes every place, and answers already known do not wait. `--max-dax-timeout`
  bounds what an agent may run beside the readers.

What is left is in [G485](gaps-done.md#g485-many-readers-on-one-server-what-is-left-2026-12-24-closed-2027-01-01): the snapshot built
for each view, a thread for each open page, the container image, a proxy and a second machine not measured. Readers held to
roles over tables of any size are measured in [benchmarks-log.md](benchmarks-log.md), with what
is left in [G606](gaps-done.md#g606-readers-held-to-roles-on-large-tables-what-is-left-2026-12-24-closed-2027-01-01).

### Flags

| Flag | Default | Meaning |
|---|---|---|
| `--max-upload-bytes N` | `4G` | largest upload (`K`/`M`/`G` suffixes) |
| `--connect-near IP:PORT` | none | repeatable (needs `--allow-network`): an address of this machine or its link that the connectors may reach, such as a database on the same host ([server-mode.md](server-mode.md#where-the-connectors-connect-2026-12-23)) |
| `--proxy URL`, `--no-proxy HOSTS` | the variables `BICRAFT_PROXY`, else those curl reads | the proxy web requests go through, and the hosts reached without it; its sign-in in `BICRAFT_PROXY_USER` and `BICRAFT_PROXY_PASSWORD` ([proxy.md](../dev/proxy.md)) |
| `--proxy-resolves` | off | the proxy is asked for names instead of the addresses the server checked: only with a proxy that refuses its own machine and its cloud's metadata service itself ([proxy.md](../dev/proxy.md#on-a-server)) |
| `--shutdown-grace SECS` | 30 | grace period of the drain (0 to 86 400) |
| `--idle-timeout SECS` | off | idle close of workspace sessions |
| `--ready-memory-percent P` | off | `/readyz` 503 above P % of `BICRAFT_MEMORY_LIMIT` |
| `--drain-on-stdin-close` | off | the end of standard input starts the drain, like SIGTERM (for supervisors without signals: Windows services, test harnesses; added with `feat/deploy`) |
| `--ui html\|egui` | the app | the page `/w/<id>/view/` opens: the app, or the HTML page it replaced (one version; [interface.md](../dev/browser-app.md#serving)) |
| `--no-viewer` | viewer on | no live viewer at `/w/<id>/view/` (`docs/dev/kubernetes.md`, "Viewer"; added with `feat/viewer`) |
| `--viewer-copies N` | 1 | read-only copies of saved files kept for readers (one per file) |
| `--max-viewers N` | 256 | private browser views kept per workspace |
| `--font-dir DIR` | none | repeatable: fonts for the characters the browser app lacks (Chinese, Japanese…), before those of `BICRAFT_FONT_DIRS` and the system's ([interface.md](../dev/interface.md#characters-the-bundled-faces-lack)); read-only, only parsed as fonts |
| `--max-concurrent-reads N` | 4 | read-only calls and viewer reads running at once on one workspace (1: one at a time; added with `feat/concurrency`) |
| `--max-waiting-reads N` | 64 | reads waiting for one of those places on one session; beyond, a read is refused at once (503, `Retry-After: 2`, "too many readers are waiting for this report") ([Many readers](#many-readers)) |
| `--max-connections N` | 128 | open connections at most, half of them event streams (one for each page open in a browser); beyond, the accept thread answers 503 `busy` (added with `feat/serve-load`) |
| `--max-connections-per-address N` | 32 | open connections per client address (an IPv6 client by its /64), but for the event streams of pages, counted for their reader (32 at most). Behind an ingress or the controller's gateway every request comes from the proxy, so this caps the whole server there; raising it trades 503s for waiting ([Load tests](#load-tests); added with `feat/serve-load`) |
| `--max-views-per-user N` | 8 | document views (a browser tab on its own file, a session of its own) one identity holds at once, over the server (added with `feat/webui-parallel-views`; docs/dev/mcp.md, "Document views") |
| `--max-views N` | 32 | document views open on one workspace |
| `--view-idle SECS` | 1800 | an unused document view closes (four times as long with unsaved edits) |
| `--recovery-dir DIR` | off (`BICRAFT_RECOVERY_DIR`) | auto-recovery: editor sessions journal their unsaved edits in `DIR/<workspace>/`, so an expired view, a dropped session or a restart loses nothing; reopening the file offers them (docs/dev/recovery.md; added with `feat/auto-recovery`). Keep it on a persistent volume, outside the workspace root; it holds users' unsaved DAX, M and names |
| `--allow-autosave` | off | the UI may save PBIP projects automatically (the snapshot's `view.limits.autosave`; saves go through the per-file check) |
| `--viewer-control` | off | the UI control channel relayed to editors' app pages, behind the server's authentication and a control token (below, "UI control channel"; added with `feat/control-serve`) |
| `--viewer-control-file F` | `control-serve.json` next to the desktop's settings | where the control token is written (owner-only) |
| `--lang TAG` | English | the language of the words in the reports for a reader whose site, page or browser gives none ([server-mode.md](server-mode.md#the-readers-language-2026-12-30)) |
| `--embed-origin ORIGIN` | none (`BICRAFT_EMBED_ORIGINS`) | repeatable: an origin (`https://host[:port]`, never `*`) allowed to frame the embed page `/w/<id>/view/embed/`; every other page keeps `frame-ancestors 'none'` (docs/dev/embedding.md; added with G162). Needs an authentication mode |
| `--embed-secret-file FILE` | off (`BICRAFT_EMBED_SECRET_FILE`) | embed tokens on, signed with this secret (at least 32 bytes; `bicraft-cli serve token embed-secret` makes one): owners issue them at `POST /w/<id>/view/embed-token` or with `bicraft-cli serve token embed` (docs/dev/embedding.md) |
| `--proxy-cert-header H` | `X-Client-Cert-S256` | the header in which a trusted TLS-terminating proxy names the client certificate's SHA-256 thumbprint, for certificate-bound tokens (RFC 8705; docs/dev/auth.md, "Certificate-bound tokens"; added with `feat/serve-mtls-tokens`); empty: off |
| `--require-bound-tokens` | off | OIDC access tokens without a `cnf` certificate binding are refused (needs an issuer, and `--tls-client-ca` or the certificate header) |
| `--tls-cert FILE`, `--tls-key FILE` | off (plain HTTP) | TLS 1.2 and 1.3 on the server's own port, from a PEM certificate chain and its key (both or neither); plain HTTP there is refused; each handshake on its connection's thread, 10 s at most; the files are checked every 5 s by content hash and a changed good set serves new connections without a restart (added with `feat/serve-tls`, reload with `feat/serve-tls-reload`) |
| `--tls-client-ca FILE` | off | ask clients for a certificate and verify it against these PEM CAs; optional for the client; a verified certificate feeds certificate-bound tokens and the certificate header is then ignored (docs/dev/auth.md, "Certificate-bound tokens") |
| `--tls-client-crl FILE` | none | repeatable (needs `--tls-client-ca`): revocation lists of those CAs, PEM or DER; a revoked client certificate, or one no list covers, fails the handshake; an expired list is still used (rustls' default); reloaded with the certificate files (docs/dev/auth.md, "Revoked client certificates"; added with `feat/serve-client-crl`) |
| `--tls-client-ocsp MODE` | `off` | `prefer` or `require` (needs `--tls-client-ca`): client certificates also checked by the OCSP responder their Authority Information Access names, during the handshake, answers cached until their `nextUpdate` (at most an hour); `prefer` lets the revocation lists decide when no answer counts, `require` refuses the certificate (docs/dev/auth.md, "Client certificates checked by OCSP"; added with `feat/serve-client-ocsp`) |
| `--tls-require-client-cert` | off | a client presenting no certificate fails the handshake (needs `--tls-client-ca`); the probes then answer without a certificate on the metrics listener, which serves them too (docs/dev/auth.md, "Required client certificates"; added with `feat/serve-require-client-cert`) |
| `--metrics-tls` | off (plain HTTP) | the metrics listener speaks the same TLS as the server's port, a client certificate always optional there (needs `--tls-cert`, `--tls-key` and `--metrics-listen`); plain HTTP is then refused on the metrics port |
| `--local-offset OFFSET` | UTC (`TZ` set: the host's zone) | Power Query's local clock (`DateTime.LocalNow`): `±HH:MM`, minutes, a time zone (`Europe/Paris`), `UTC` or `machine` (docs/formats/data-sources.md, "Clock"; added with `chore/deploy-followups`) |

In Kubernetes these flags are chart values (docs/dev/kubernetes.md, "Values reference" and
"Viewer"): `viewer.documentViews.perUser` / `.perWorkspace` / `.idleSeconds`
(`--max-views-per-user`, `--max-views`, `--view-idle`; 0 keeps the server's defaults),
`recovery.*` (`--recovery-dir` on a claim of its own, mounted at `/var/lib/bicraft/recovery`,
outside the workspace root; on by default) and `recovery.allowAutosave`, `viewer.control.*`
(`--viewer-control`, the token from a Secret as `BICRAFT_VIEWER_CONTROL_TOKEN`: the pod's file
system is read-only, so no token file), `viewer.embed.*` (`BICRAFT_EMBED_ORIGINS`, and the
embed secret from a Secret as the file `BICRAFT_EMBED_SECRET_FILE` names), `server.localOffset`. The controller has the same under
`workspaces.pod.*` and `workspaces.recovery.*`. TLS and certificate-bound tokens (off by
default): `tls.secretName` (a `kubernetes.io/tls` Secret mounted read-only, `--tls-cert` and
`--tls-key`; both probes switch to HTTPS), `tls.clientCa.secretName` or `.configMapName` with
`.key` (`--tls-client-ca`), `tls.clientCrl.secretName` or `.configMapName` with `.key`
(`--tls-client-crl`), `tls.requireClientCert` (`--tls-require-client-cert`; both probes move to
the metrics port), `auth.trustedProxy.certHeader` (`--proxy-cert-header`) and
`auth.requireBoundTokens` (`--require-bound-tokens`); the controller chart has the last two for
its gateway, which has no TLS of its own.

Library defaults (`HttpConfig`): `max_upload_bytes`, `upload_limits` (30 s stall, 2 h),
`zip_limits` (`ZipLimits`), `commit_wait` (30 s), `idle_timeout`, `ready_memory_percent`.

Residual risks: a second process serving the same root would remove the first one's upload temp
folders at start; one server per root (one pod per volume) is the supported setup. Hard links
cannot arrive through uploads (ZIP has no such entry, and `PUT` writes new files only).

## The live viewer on a network

**Implemented** (stage 2, 2026-10-28, branch `feat/viewer`): `bicraft-cli serve` serves the viewer
itself, under each workspace's prefix, rather than letting `crates/view` leave loopback (`bicraft
view` is unchanged: loopback only, no authentication). Operations: `docs/dev/kubernetes.md`, "Viewer";
browser credentials and CSRF: `docs/dev/auth.md`, "The viewer in a browser"; what readers see:
`docs/dev/auth.md`, "Roles".

| Item | `bicraft-cli view` (local, unchanged) | `bicraft-cli serve` (server mode) |
|---|---|---|
| Bind address | 127.0.0.1 only (`start_with` refuses others) | the MCP listener: no second port |
| `Host` check | localhost names only | the server's allow-list (`--public-url`, `--allow-host`), DNS rebinding still refused |
| Authentication | none; random per-run token in the page | the MCP endpoint's: trusted identity header (oauth2-proxy, the primary browser path), bearer tokens, plus a cookie from a one-time login URL; the workspace ACL (404 like a missing workspace) |
| CSRF / origin | token + `Origin` + `Sec-Fetch-Site: same-origin` | the same three, per page; the expected origin is the configured public origin |
| TLS | none | terminated at the ingress, or by the server itself (`--tls-cert`, `--tls-key`) |
| Open in Desktop | `POST /api/open-in-desktop` launches the OS handler | no such route; the page downloads the saved file through `/w/<id>/files/` |
| Workspace scope | one viewer per process | `/w/<id>/view/…`; the page uses relative URLs, so one page serves both |
| Who sees what | one session, shared with the agent | editors: the editor session (their MCP session); readers: saved files only (the clean editor session, else one shared read-only copy per file); every page: a private view state (slicers, selections, page) |
| Limits | bodies ≤ 64 KiB, 16 queued interactions, caps on connections and assets | bodies ≤ 64 KiB; `--max-viewers` views per workspace; event streams at most half the connection cap; `--viewer-copies` copies; `--rate-limit` per identity and `--auth-failure-limit` per address (off by default, docs/dev/auth.md "Rate limits") |

**Decision: private views over shared sessions.** The two reader questions left by the roles lot:

1. *Readers must not see an editor's unsaved edits, and one viewer's slicers must not change
   another's view.* Chosen: a **private view state per page** (the engine's `Interactions`, a few
   KB) evaluated over a **shared session** (`Session::snapshot_view`, `Session::interact_view`):
   readers share the clean editor session when it has their file open, else one read-only copy per
   saved file. Memory is one model (two while an editor holds unsaved edits), whatever the number
   of readers; evaluated visuals are cached per session and reused by every view with the same
   filters. Rejected: a copy per reader (N times a 100 M-row model) and the session's own view
   state (one viewer's click changing everyone's page, as `bicraft-cli view` does locally).
2. *A reader opening a file must not drop an editor's undo history.* A reader's `file.open` is
   private: it names the file that reader reads (served from the shared copy of its saved state)
   and never runs on the editor session.
3. *Browser tabs on different files at once* (2026-11-05, `feat/webui-parallel-views`): a
   **document view** is a private session of its own on one workspace file (an editor's; a
   reader's reads the saved state as above), opened by `POST …/view/api/session {"file"}` and
   called at `/w/<id>/mcp/view/<view>`; capped per user and per workspace, idle-closed, refused
   when memory is short; saves are checked per file (`file_conflict`). The workspace's session
   and its clients are unchanged ([mcp.md](mcp.md), "Document views").

### UI control channel (`--viewer-control`)

Added with `feat/control-serve` (2026-11-05; [gaps.md](../gaps.md) G39). The desktop's control
channel ([interface.md](../dev/interface.md#control-channel-in-the-browser), "Control channel": the same methods and replies) relayed to
the browser app pages of each workspace, so an editor's agent drives its own app page and takes
screenshots of it: open a file in a document tab, run a command as its button does, switch tabs
and pages, the palette and the forms, `ui.screenshot`. Off by default; off, the routes below
answer 404 and the app page has no control slot.

```text needs-server
bicraft-cli serve --root R --viewer-control [--viewer-control-file F]   # token in F (owner-only)
BICRAFT_SERVER_TOKEN=<an editor's API token> \
  bicraft-cli ui --serve --workspace sales ui.inspect                   # the default token file
bicraft-cli ui --url https://bi.example.com/w/sales/view/ server.views  # BICRAFT_CONTROL_TOKEN
bicraft-cli ui --serve --workspace sales --view-id <view> ui.screenshot --out page.png
```

| Request | Who | Effect |
|---|---|---|
| `POST /w/<id>/view/api/control[?v=<view>]`, the request object as the body | the agent: an editor credential (bearer or proxy headers, never the viewer cookie) and `X-Bicraft-Control: <control token>` | relayed to one of the caller's app pages; the answer is the page's reply |
| `GET /w/<id>/view/api/control` | the same | the caller's views: `{pages: [{view, connected, docs: [{view, file}]}]}` (`bicraft-cli ui … server.views`) |
| `GET /w/<id>/view/api/control/events?v=<page view>` | the app page (its viewer credentials, the cookie included) | Server-Sent Events, the requests for this page |
| `POST /w/<id>/view/api/control/reply?v=<page view>` | the app page: the view's token in `X-Bicraft-Token`, same origin | the reply to a request this page took |

- **The control token.** New at each start (128 bits) and written, never printed, to an
  owner-only file: `--viewer-control-file F`, else `control-serve.json` next to the desktop's
  settings (`%APPDATA%\BIcraft`, `~/Library/Application Support/BIcraft`, `~/.config/bicraft`), `{"kind": "serve", "url", "token",
  "pid"}` (`url`: `--public-url`, else the listen address); removed after the drain. An operator
  who supplies the token instead (a Kubernetes secret) sets `BICRAFT_VIEWER_CONTROL_TOKEN` (32
  to 256 visible ASCII characters); no file is written then unless `--viewer-control-file` is
  given. Owner-only means mode 0600 on Unix, and on Windows an explicit access list: inheritance
  removed, one entry, full control for the user's SID (set through `icacls`, before the token
  is written). `--viewer-control` needs the browser app embedded and the viewer on.
- **Which page.** A request goes to one app page of the **caller's own identity**, never
  another's: `?v=` naming one of its page views (each app page load is one), or a **document
  view** that page opened (`POST …/api/session?v=<page view>`, as the app does for each document
  tab): the page switches to that file's tab first, as a click on the tab does, then runs the
  request there. Without `?v=`: the caller's app page connected last. A document view no app
  page opened (a native client's) answers 409; a view of someone else, 404; no page of the
  caller connected, 503.
- **Security model.** Two credentials, both required on the agent's route: the server's own
  (the identity, checked against the ACL: editors and owners only, 403 for readers) and the
  control token, which only the file's owner (or the operator) holds. A web page cannot use the
  route: a request carrying `Origin` or `Sec-Fetch-Site` is refused (403), even with both, and
  the browser cookie never authenticates it. The page's routes need the viewer's usual
  credentials and, for replies, the view's own token and the same-origin checks of
  `/api/interact`; a page's stream is its owner's (another identity's `?v=` is a 404), and only
  the page a request went to can answer it. A relayed request can do what the page can: the
  page's own credentials run its commands (an editor's document view, its MCP endpoint), so the
  channel adds no right the identity does not have; it adds the reach of an agent into that
  identity's open browser tab. The page never sees the control token.
- **Caps.** Requests per workspace at most 200 a second (429), at most `--queue` waiting
  (`queue_per_workspace`, 8 by default; 64 at most: 503), bodies at most 1 MiB (and
  `--max-body-bytes`), replies at most 48 MiB (a screenshot), 60 s for a reply (a request no page
  took by then never runs; one it took is "outcome unknown"). Page streams count against the
  viewer's stream cap (half the connection cap) and `--max-viewers`; a drain ends them at once.
- **Metrics.** `bicraft_control_requests_total` counts the agents' requests that reached the
  relay (requests and listings), `bicraft_control_request_errors_total` those that failed
  (refused, no page, timed out, or a reply with `"ok": false`).
- **In Kubernetes.** The chart's `viewer.control.enabled` with `viewer.control.existingSecret`
  (the controller: `workspaces.pod.viewerControl.existingSecret`) passes the token as
  `BICRAFT_VIEWER_CONTROL_TOKEN`; agents call `<public URL>/w/<id>/view/api/control` with their
  credential and `X-Bicraft-Control`. The controller's gateway forwards the header and the
  `/w/<id>/view/…` and `/w/<id>/mcp/view/<view>` routes as they are (only credentials and
  identity headers are replaced: `gateway::tests::view_and_control_routes_reach_the_pod_with_the_control_header`).
- Tests: `crates/mcp/tests/http_control.rs` (the page played by raw HTTP: routing by default, by
  page and by document view; the listing; every refusal; replies only from the page that took
  the request; the drain; the metrics); `apps/bicraft-cli/tests/browser_control.rs` (headless Firefox,
  ignored by default: [interface.md](../dev/interface.md#control-channel-in-the-browser), "Control channel in the browser").

## File storage and path sandboxing

**Implemented** (stage 1 lot 1, 2026-10-26): `docs/dev/server-mode.md` has the rules, the full path-parameter
audit (16 commands, 26 parameters) and the process/network audit of every command.

Commands take **client-supplied filesystem paths** today, which is correct for a local tool and a
critical hole on a server:

- `file.open {path, data_root, cache_abf}` (`commands.rs`), `file.save_as {path}` and
  `project.new {dir}` (`save.rs`), `convert {path}` (`convert.rs`), `report.render {out}`
  (`render.rs`), image and custom-visual imports (`images.rs`, `custom_visuals.rs`), theme
  import/export (`theme_edit.rs`), VPAX export (`vpax.rs`), `data_root` for Power Query
  `File.Contents` (`datasrc.rs`, already a sandbox root for M reads).

Needed: a **workspace root** on `Session` (like `data_root`, but mandatory in server mode). Every
path parameter is resolved relative to it, rejected when absolute, when it contains `..` after
normalization, or when its canonical form (symlinks resolved) leaves the root. One helper in
`engine/src/paths.rs`, called by every command above, with a test per command. `data_root` and
`cache_abf` must also stay inside the root.

Storage layout per workspace: `/<root>/<workspace-id>/` holding the PBIX or PBIP folder, the
`.pbi/` local files (`cache.abf` when present), renders and exports. Files arrive through an
**upload endpoint** (multipart or raw PUT, size-capped, streamed to disk, never buffered whole) and
leave through a download endpoint; the agent then calls `file.open {path: "model.pbix"}`. **Implemented**
(raw `PUT`, streamed, capped; zipped projects by `POST`): "Operating `bicraft-cli serve`", "Files".

Backing store options (open question 2): a `PersistentVolumeClaim` per workspace
(`ReadWriteOnce`, simplest, survives pod restarts), or object storage (S3/Azure Blob/MinIO) synced
to an `emptyDir` on open and written back on save. Object storage needs a client crate and
credentials; a PVC needs neither.

## Container image

**Implemented** (`feat/deploy`): `deploy/docker/Dockerfile`, `docs/dev/kubernetes.md`. No CA bundle is needed:
the HTTPS clients use the Mozilla roots compiled into the binary (`webpki-roots`), and an organization's
own from the file `BICRAFT_CA_FILE` names ([auth.md](auth.md#an-organizations-own-authority)).

- **Binary**: the existing `dist` musl build (static-pie). Image `FROM scratch` (or distroless
  static) + the binary + CA roots only if the Databricks refresh is enabled: about 25 MB. The
  musl allocator is slower under heavy multithreaded allocation (`docs/dev/releasing.md`); measure the
  engine bench in the container and switch to a glibc build on distroless/base, or link mimalloc,
  if it costs more than a few percent.
- **Non-root** (`runAsNonRoot`, fixed UID), `readOnlyRootFilesystem: true`, all capabilities
  dropped, `seccompProfile: RuntimeDefault`.
- **Writable volumes**: the workspace volume, and a spill volume for `BICRAFT_SPILL_DIR` and the
  temp dir (`TMPDIR`). The spill volume must be disk-backed: `beyond-ram.md` warns that a `tmpfs`
  `/tmp` lives in memory and defeats the budget; use `emptyDir` without `medium: Memory`, with a
  `sizeLimit`.
- **Threads**: set `BICRAFT_SCAN_THREADS` to the pod's CPU limit explicitly (Rust's
  `available_parallelism` reads the cgroup quota on Linux, but an explicit value is
  reproducible), `BICRAFT_AGG_THREADS` to a quarter of it.
- **Probes** (implemented, "Operating `bicraft-cli serve`"): `GET /healthz` for liveness, `GET /readyz`
  for readiness (503 while draining; optionally while reserved memory is above a share of
  `BICRAFT_MEMORY_LIMIT`). Neither touches model data.
- **Graceful shutdown** (implemented): on `SIGTERM`, `/readyz` and new requests answer 503, running
  requests get `--shutdown-grace` (default 30 s; keep it a few seconds under
  `terminationGracePeriodSeconds`), longer DAX queries are cancelled, **nothing is saved
  implicitly** (an unsaved workspace is reported, not written), sessions and their spill files and
  the upload temp folders are removed, exit 0 or 3.

## Kubernetes topology

**Stage 1 implemented** (`feat/deploy`): the Helm chart `deploy/helm/bicraft` (one static release per
workspace) and `deploy/manifests/`. **Stage 2 implemented** (`feat/controller`): the controller, see
"Workspace controller (stage 2)" below.

**One pod per open workspace (recommended).** Each pod runs `bicraft-cli serve` (new subcommand) with
one `Session`, the model warm in memory, its own memory limit sized from the table above, and its
own volume. Routing: the ingress maps `/w/<id>/` to that pod's Service. Isolation between
customers is the pod boundary, memory accounting is the cgroup, and a crash or OOM loses one
workspace only. Cost: one idle pod per open model; scale to zero after an idle timeout.

**Shared pods (several sessions per process)**: cheaper for many small models (a 1 M-row model
peaks at 0.11 GB). Possible in code (sessions are independent, the budget is per session) but
needs a process-wide memory cap across sessions, consistent-hash routing by workspace id at the
ingress (sticky), and gives weaker isolation. Stage 3 at the earliest, for small models only.

Components:

- **Controller** (stage 2): a small service that creates the workspace (PVC, upload URL), starts
  the pod (a `Deployment` with one replica or a bare `Pod`/`StatefulSet` ordinal), registers the
  route, and deletes the pod after the idle timeout. Without it (stage 1), one static `Deployment`
  per model, declared by hand.
- **Ingress**: NGINX or Gateway API; path routing, TLS, OIDC (oauth2-proxy), body-size limits, SSE
  without buffering (the spec asks the server to send `X-Accel-Buffering: no`), request timeouts
  longer than the longest allowed DAX query (600 s).
- **Cold start**: pod scheduling + image pull (small image, seconds) + copying the model to the
  volume (bandwidth-bound; none with a PVC) + `file.open` (0.44 s at 100 M) + the first query.
  Aggregations rebuild in the background after each start: they are not persisted today.
- **Autoscaling**: per writable workspace it is 0 or 1 pod (a `Session` cannot be split). Cluster
  capacity scales with the cluster autoscaler. Horizontal scaling of *one* model (read replicas of
  a read-only report) is a stage-3 option: N pods open the same saved file read-only. **Done in
  the server and the Helm chart** (2026-12-12, `feat/serve-read-replicas`): `bicraft-cli serve
  --read-only` serves every caller as a reader and writes nothing under the root
  ([server-mode.md](../dev/server-mode.md), "Read-only servers"); the chart's `server.readOnly` allows
  `replicaCount` above 1 with a RollingUpdate and an optional PodDisruptionBudget
  ([kubernetes.md](kubernetes.md), "Read replicas"). Left: the controller's `readReplicas`.
- **Secrets**: the Databricks token as a Kubernetes `Secret` mounted as an env var, only in pods
  of workspaces that enabled refresh; OIDC client secret only in the auth proxy.
- **Observability** (implemented, stage 2, `feat/metrics`: `docs/dev/kubernetes.md`, "Observability"):
  structured logs to stderr (`--log-format json` / `BICRAFT_LOG_FORMAT`: one JSON line per request
  with route, workspace id, caller kind, command id, status, outcome, duration, sizes; no data, no
  file names, no user ids); Prometheus metrics on a separate listener (`--metrics-listen`, no
  authentication, `/metrics` only, never on the MCP port: requests, command latency histograms, queue
  and in-flight, open workspaces, memory limit use, evictions and spill bytes, aggregation build state,
  open/save durations, drain state); Helm values, ServiceMonitor and a Grafana dashboard
  (`deploy/grafana/`). Tracing later.

## Workspace controller (stage 2)

Design chosen 2026-10-27 (branch `feat/controller`). Goal: workspaces are created, started,
routed, stopped when idle (scale to zero) and deleted on demand, instead of one Helm release
declared by hand per workspace.

### Choice: a CRD reconciled by `bicraft-cli controller`, which is also the gateway

- **A `BicraftWorkspace` custom resource** (`bicraft.dev/v1alpha1`, namespaced, short name
  `bws`; the group `bicraft.dev` is a placeholder until the project's domain is chosen, and is
  configurable: `crdGroup` in the controller configuration, `crd.group` in the chart). The resource is the source of truth: `kubectl get bws` lists workspaces, GitOps tools
  can declare them, and the controller's HTTP API is a thin layer that creates and deletes these
  objects. `metadata.name` is the workspace id (a DNS label of at most 40 characters, so the
  derived names `bws-<id>` fit the 63-character limits).
  - `spec`: `sizeClass` (a class the admin defined; the class fixes memory limit, budget, CPU,
    aggregations, spill size and the default and largest volume), `volume` (`size`,
    `storageClass`, `reclaimPolicy: Retain | Delete`), `idleTimeoutSeconds` (0 = never stop),
    `grants` and `readers` (subjects of `docs/dev/auth.md` with editor and reader access: `token:agent`,
    `group:bi-team`, `email:…`; each opens this workspace only), `egress` (names of admin-defined egress profiles: CIDRs, ports, and
    optionally the Databricks token Secret), `suspend` (force zero replicas).
  - `status` (subresource): `phase` (`Pending`, `Idle`, `Starting`, `Running`, `Failed`),
    `message`, `endpoint` (`<public URL>/w/<id>/mcp`), `lastActivity` (RFC 3339), `readyReplicas`,
    `volumeClaim`, `observedGeneration`.
- **Model sizes stay admin parameters** (decision 5): users pick a class name, never raw
  memory or CPU; a requested volume above the class's maximum is refused (`Failed`).
- **The controller owns, per workspace**, a `Deployment` `bws-<id>` (1 or 0 replicas, Recreate,
  the same pod as the stage-1 chart: non-root 65532, read-only root, no capabilities, seccomp,
  disk-backed `/tmp`, probes, memory limit = `BICRAFT_MEMORY_LIMIT`, half of it and 256 MiB), a `Service`, a
  `NetworkPolicy` (ingress only from the controller's pods, egress DNS plus the chosen profiles)
  and a `PersistentVolumeClaim` `bws-<id>-data`. Everything is written with **server-side
  apply** (one idempotent PATCH per object, field manager `bicraft-controller`) and carries an
  `ownerReference` to the workspace, so **deleting the workspace is deleting the resource**: the
  Kubernetes garbage collector removes the children. The PVC gets the owner reference only with
  `reclaimPolicy: Delete`; with `Retain` (the default) it outlives the workspace, and a workspace
  created again under the same name adopts it. No finalizer is needed.
- **The reconciler is level-triggered**: every few seconds (and at once after an API call) it
  lists the workspaces and their children, computes the desired objects from the spec and the
  runtime state (awake or not), applies what differs and writes the status. A restart loses
  nothing: whether a workspace is awake is read back from its Deployment's replica count.
- **The controller is also the gateway** (router + activator): one `Ingress`/`HTTPRoute` sends
  `/w/…`, `/api/…` and `/.well-known/oauth-protected-resource…` to the controller's Service. It
  authenticates the request with the same code and the same three modes as `bicraft-cli serve`
  (`bicraft-auth`), checks the `Host`, checks the workspace's grants, then forwards the request to
  `bws-<id>:7878` and streams both directions without buffering (SSE, 4 GiB uploads, downloads;
  one request per connection, as `bicraft-cli serve` answers `Connection: close`).
  - **Nobody bypasses the gateway inside the cluster.** The forwarded head carries no credential
    (`Authorization` and identity headers removed); the identity the gateway checked travels in
    `X-Bicraft-Gateway-User`/`-Email`/`-Groups`. Workspace pods run `bicraft-cli serve` in
    trusted-header mode only, trusting those headers from the controller pod's address (`POD_IP`,
    or admin-set CIDRs), with the grants `group:bicraft-gateway-editor=<id>` and
    `group:bicraft-gateway-reader=<id>` (reader access, `docs/dev/auth.md` "Roles"): the gateway enforces
    the workspace's grants and sends the level it granted as that group, and their `NetworkPolicy` admits the controller's pods only. A pod elsewhere in the cluster is
    refused by the policy and, without it, by the trusted-address check.
  - **Availability**: one controller replica is a single point of failure and the upload
    bandwidth path. Since 2026-12-23 a second one can stand by ("Two controllers, one leader"
    below); several serving at once, so that the data path scales, are not done.
  - **Wake on request**: a request for a workspace at zero replicas sets it awake, applies 1
    replica, and holds the request until the pod's `/readyz` answers 200 (default limit 180 s,
    then 503 with `Retry-After`). Unauthenticated or unauthorized requests never wake anything.
  - **Idle stop**: the gateway sees every request, so activity is exact: a workspace with no open
    connection and no request for `idleTimeoutSeconds` goes back to 0 replicas. The pod drains as
    in stage 1 (nothing saved implicitly: an agent must save before going idle; a session holding
    unsaved changes is reported in the pod's log). `lastActivity` is published in the status.
  - Why in the data path rather than routing the ingress straight to each pod: it works with any
    ingress controller or Gateway implementation (one static route), wake-up needs no
    ingress-specific fallback, activity needs no extra signal from the pod, and network policy can
    say "only the controller reaches workspace pods". Cost: one extra hop and the bytes copied
    once more by a `std` thread per connection (the same model as `bicraft-cli serve`).
- **Admin/agent API** (same authentication; creating and deleting needs an admin subject, from
  `--admin` / `BICRAFT_CONTROLLER_ADMINS`): `GET /api/v1/workspaces` (the ones the caller may
  open; all for admins), `POST /api/v1/workspaces` (a JSON body shaped like `spec` plus `name`),
  `GET` / `DELETE /api/v1/workspaces/<id>`, `POST /api/v1/workspaces/<id>/wake` and `/stop`.
- **No new dependency.** The Kubernetes API is reached by a small hand-written client over
  `ureq` + rustls (already used by `bicraft-auth` and `bicraft-databricks`): in cluster, the
  service-account token (projected, re-read every minute and after a 401, as the kubelet rotates
  it) and the API server verified against the service account's CA; outside, `--kube-api URL` (e.g. `kubectl
  proxy`). The controller needs five verbs on five resource types. `kube-rs` was considered and
  rejected: it brings tokio, hyper, tower and `k8s-openapi` (hundreds of crates, a long build,
  async below the CLI), for list/apply/delete calls that are a few lines each with server-side
  apply. Watches are not used (polling every few seconds is enough for tens of workspaces; a
  watch can come later without changing the design).
- **Code**: crate `bicraft-controller` (L6, beside the MCP server and the viewer; depends on
  `bicraft-auth`, `bicraft-http`, `serde`, `serde_json`, `ureq`; no async runtime, no
  engine), subcommand `bicraft-cli controller` in the same binary and image (one image to build,
  scan and sign). The reconciler talks to a `Kube` trait, so `cargo xtask ci` tests it against an
  in-memory fake; the gateway is tested against a fake upstream.
- **Deployment**: chart `deploy/helm/bicraft-controller` (the CRD as a template, so its group follows
  `crd.group`, kept on uninstall, the controller's
  Deployment with the same security context as a workspace pod, a `ServiceAccount`, a
  namespaced `Role` with least privilege: `bicraftworkspaces` get/list/create/patch/delete and
  their status patch; `deployments`, `services`, `persistentvolumeclaims`, `networkpolicies`
  get/list/create/patch; nothing else, no `delete` on children since the garbage collector does
  it, no access to pods or secrets), a `ConfigMap` with the classes, egress profiles and
  workspace pod settings, and optional `Ingress`/`HTTPRoute`.
- **Scope cut for this lot**: one controller replica (a second one since: next section), polling
  instead of watches, workspaces start at zero replicas and wake on their first request, no
  per-workspace Secrets created by the API (a Databricks token comes from an admin-defined egress
  profile). The viewer, document views and the UI control channel go through the gateway like
  every `/w/<id>/…` path; each workspace also gets a recovery claim `bws-<id>-recovery`
  (`--recovery-dir`) unless `workspaces.recovery.enabled` is false.

## Controller: two replicas, read replicas, lasting logins

Design of 2026-12-23 (branch `claude/controller-replicas`). All three are off by default; with them off
the controller makes the same calls and the same objects as before.

### Two controllers, one leader

**One replica leads, the other stands by.** The gateway keeps in memory which workspaces are awake
and which requests run, and the idle stop is only right when one process sees every request. So the
second replica does not serve: `/readyz` answers 503 `standby`, the Service sends it nothing, and it
reads the lease only. Two serving gateways would need the running requests of both merged before each
idle stop, through the API server, with a race a request can lose; that is not done.

- **The lease** is a `coordination.k8s.io/v1` `Lease` named after the release, in its namespace. The
  leader renews it every 2 s; it lasts 15 s. Each write is a `PUT` carrying the `resourceVersion` it
  read, so of two takers the API server refuses one (409).
- **No wall clock decides.** The leader counts its 15 s from *before* it sent the renewal; the
  standby counts 15 s from *after* it read the record's last change, both on their own monotonic
  clock. The standby's count therefore ends after the leader's, whatever the machines' dates say.
  `renewTime` is written for people and never read. What is assumed is that the two clocks run at
  about the same rate.
- **Every write to the API goes through the lease** (`Leased`, `crates/controller/src/leader.rs`): it
  is refused unless more than 5 s of the lease are left, and a call is given up after 5 s, so a
  leader cut off has no call running when another takes over. One thing stays open, as with any lease: a
  write the API server had already received and applies late, after its sender gave up. The next leader's
  passes put the object right (within 5 minutes, the drift repair).
- **Taking over**: a new leader starts with an empty state and reads which workspaces are awake from
  their Deployments, as a restart does. It stops nothing for idleness until the idle timeout *plus*
  the shutdown grace has passed, since the replica it follows may still be finishing requests.
- **Losing the lease.** A leader that cannot renew stops writing, says 503 on `/readyz`, and goes on
  forwarding to workspaces that run: during an API server outage nobody can take over and readers
  keep their reports. If it renews later and nobody led in between, it goes on with its state. If it
  sees another holder it drains and exits (code 4); the kubelet starts it again as a standby.
- **Stopping**: on SIGTERM the leader stops writing, waits for its running calls, and empties
  the lease, so the standby leads within about 2 s. After a crash it takes up to 17 s, and the
  crashed one, started again as another holder, may be the one that leads next.
- **`workspaces.gatewayTrustedCidrs` is required.** A workspace pod trusts identity headers from the
  controller's own address by default; a take-over would change that address in every Deployment
  and restart every awake workspace. With two replicas the chart and the controller refuse to start
  without the pods' range. The NetworkPolicy still admits the controller's pods only.
- **What it costs.** The standby is never Ready: `kubectl rollout status` does not finish, and an
  alert on unavailable replicas fires. An upgrade replaces both pods at once (a rolling update would
  wait for a standby to become Ready), so it interrupts as today. A Ready standby would need the
  leader to change pod labels or EndpointSlices, rights far wider than a lease.
- **Rights added**, only when `controller.replicas` is above 1: `create` on `leases` (RBAC cannot limit
  a create to a name) and `get`, `update` on the one lease of that name. No `list`, `watch`, `patch`
  or `delete`.

### Read replicas of a workspace

`spec.readReplicas: N` (0 by default, at most `workspaces.maxReadReplicas`, 4 unless the admin
changes it) adds N pods of `bicraft-cli serve --read-only` beside the workspace's pod.

- **Objects**: a second Deployment, headless Service and NetworkPolicy, all named `bwr-<id>` (a
  prefix of their own: `bws-<id>-read` could be another workspace's). They wake and sleep with the
  workspace. Back at `readReplicas: 0` the Deployment goes to 0 and stays, without pods, until the
  workspace is deleted: the controller keeps having no right to delete.
- **The pod** is the workspace's, with the volume mounted read-only, and without the recovery journal,
  autosave, the control channel, the embed secret and any editor or owner grant.
- **Who goes there**: readers (`readers`, `auth.readerGrants`), with their model roles. Editors,
  owners, embed pages and embed tokens stay on the workspace's pod, the only one that knows the tokens
  revoked.
- **A reader stays on one pod**, since a browser view lives in the memory of the pod that made it. The gateway
  resolves the headless Service (ready pods only), picks a pod from the reader's name, and keeps it
  while the pod is listed and the reader came within the hour. With no replica ready the workspace's
  pod serves them, as it does today.
- **The volume**: a `ReadWriteOnce` claim can be mounted by several pods of one node, so all pods of a
  workspace with replicas are required to share a node (`podAffinity`). With `spec.volume.accessMode:
  ReadWriteMany` they spread. Going from 0 to more replicas on a `ReadWriteOnce` claim restarts the
  workspace's pod, which must carry the same rule.

### Logins and readers' state across restarts

- **`bicraft` chart**: `viewer.logins.enabled` adds a small claim and `--viewer-logins-dir`. Refused
  with `replicaCount` above 1: each pod would write its own list of logins over the others'.
- **Controller chart**: `workspaces.pod.viewerLogins` passes `--viewer-logins-dir` on the workspace's
  recovery claim (`.viewer-logins` in it; no workspace id starts with a dot), so it needs
  `workspaces.recovery.enabled`. Behind the gateway it matters more than logins: without it an idle
  stop forgets the embed tokens an owner revoked.

## Security review items

1. **Path traversal** from client paths (see "File storage"). Blocking for any network exposure. **Done** (stage 1 lot 1): `docs/dev/server-mode.md`.
2. **Commands that touch the host**: `file.open_in_desktop` and the viewer's open route launch an
   OS handler (`desktop_open.rs`); disable in server mode. Audit every command for process launch
   or network access; keep a server-mode deny-list in `engine` (`Command` gets a flag). **Done**: `docs/dev/server-mode.md`.
3. **Resource exhaustion**: upload size cap; PBIX decompression already caps allocations
   (never-crash rules) but the caps were set for a desktop machine; memory budget mandatory in
   server mode; DAX `timeout_ms` capped lower than 600 s per deployment; render size caps; batch
   length cap (`batch`); per-identity rate limits. **Done** (2026-12-11) for the memory limit
   (always set in server mode), the DAX timeout and batch caps (`docs/dev/server-mode.md`, "Caps") and
   the rate limits per identity and per address (`docs/dev/auth.md`, "Rate limits").
4. **Hostile files**: inputs are already treated as hostile (fuzzing, `docs/dev/checks.md`); a server
   makes that the main attack surface. Keep the fuzz smoke in CI and add the HTTP parser to it.
   **Done** (2026-12-11): the `http_request` and `zip_extract` targets and smoke tests (see
   "Security review, 2026-12-11" below).
5. **Authentication and ACL**: identity from the ingress, a workspace ACL (owner, readers,
   editors), viewer read-only for readers (`--read-only` exists for `bicraft-cli view`). **Done for
   MCP** (stage 1): `docs/dev/auth.md` (three modes, ACL with editor grants); **readers done for MCP and
   files** (stage 2, `docs/dev/auth.md` "Roles"); **the viewer for readers and editors done** (stage 2,
   `feat/viewer`); **the owner level done** (2026-12-11: an owner also ends every browser login of
   the workspace; `docs/dev/auth.md`, "Roles"), with a logout route, browser logins kept across
   restarts on request, the tokens file reloaded without a restart and token introspection
   (RFC 7662).
6. **Origin and DNS rebinding**: MCP spec requires `Origin` validation; reuse the viewer's code.
7. **Multi-tenancy**: one namespace per tenant or at least `NetworkPolicy` isolation; no shared
   volumes between workspaces.
8. **Supply chain**: the release already generates `THIRD_PARTY_CRATES.md` from `cargo metadata
   --locked`; dependency licences, sources and advisories are checked by `cargo deny` on every
   push (`deny.toml`, docs/dev/checks.md, M11.5); image scanning and a signed image remain.

## Security review, 2026-12-11

Scope: the HTTP surface of `bicraft-cli serve` (`bicraft-http`, `bicraft-auth`, `crates/mcp/src/http*`,
`apps/bicraft-cli/src/serve_cmd.rs`) and the controller's gateway and admin API
(`crates/controller/src/gateway.rs`). Method: a code review against [auth.md](auth.md),
[server-mode.md](../dev/server-mode.md) and this note; two new cargo-fuzz targets with smoke tests
(`http_request`, `zip_extract`, [checks.md](../dev/checks.md#fuzzing)); a black-box run from the network side
against a Linux build on loopback with API tokens, a trusted header, the rate limits and persisted
browser logins, driven with `curl` and raw sockets. Every fix landed with a test seen failing first.

**Fixed.**

| Area | What was wrong | Now |
|---|---|---|
| Header parsing | A header value could hold a bare CR, NUL or another control byte; the request was accepted and the value reached handlers, logs and, through the controller's gateway, a pod | The parser refuses a C0 control byte other than tab in a value with 400 (RFC 9110 §5.5) |
| Per-address caps | The connection cap per address and `--auth-failure-limit` counted each IPv6 address apart, and a client usually holds a whole /64 | Both count an IPv6 client by its /64 and an IPv4-mapped address as IPv4 |
| Browser logins | A viewer login made with an API token outlived the token: removing or rotating it (a tokens-file reload, or a restart with `--viewer-logins-dir`) left the cookie working, with the groups and roles of the old entry | A login made with a token is bound to that token's hash and takes its current groups and roles; it ends when the token is removed or rotated |
| ZIP upload, directory size | The zip crate reads the whole central directory into memory before the entry count can be checked | The directory is read under a budget of 512 bytes per allowed entry (plus 1 MiB), refused with 413 past it |
| ZIP upload, declared count | The zip crate reserves memory for the entry count a zip64 end record declares, bounded only by the file's size, before reading an entry: about 6 bytes of memory per byte uploaded | The declared count is checked before the archive is opened (413 past the entry cap). Measured on a 92 MB archive declaring a million entries: the server's peak memory stayed at 18 MB (231 MB before) |

**Checked, holds.** Requests: one request per connection (no keep-alive, no pipelining), so a
second request on a connection is never read; `Transfer-Encoding` refused (411), conflicting or
list-valued `Content-Length` refused (400), duplicate `Host`, `Authorization`, cookie and identity
headers refused (400), obs-fold, a space before the colon, absolute-form targets and `CONNECT`
refused; heads capped (431), targets capped (414), head deadline 10 s (408), the MCP body read in
60 s, bodies over the cap refused before reading (413), the connection caps answer 503. The
gateway reads a head with the same parser and the pod serves one request per connection, so the
two cannot disagree on where a request ends. Authentication: API tokens are compared as SHA-256
digests in constant time and the login cookie is looked up by its digest; tokens are never accepted from a query string or
Basic credentials; the identity header is accepted only from a trusted proxy address and refused
(400) from anyone else; a non-granted workspace answers 404 with the same body as a missing one
on MCP, files and the viewer; readers get 403 on every write. Browser side: the cookie is
`HttpOnly`, `SameSite=Lax`, scoped to the workspace's path, `Secure` behind https, valid only for
the viewer and file reads (never MCP or file writes); one-time login codes are single-use and live
60 s; `POST` routes need the view's token and a same-origin `Origin`; MCP needs
`application/json`, an `Mcp-Method` header and an allowed `Origin`; the `Host` allow-list blocks
DNS rebinding. Files: percent-decoded `..`, backslashes, drive letters, NUL, overlong UTF-8,
absolute paths, the reserved temp folder and paths through a symbolic link are refused (400, 403
or 404) on read, write and delete; no route creates a link; the workspace root cannot be deleted.
Archives: zip-slip, absolute and drive names, links, special files, encrypted entries, names that
collide in ASCII case and expansion bombs are refused before a byte is written. Logs and metrics:
the request log carries no path, token or query; no token value appeared in the logs, the metrics
or the persisted logins (checked by value on the black-box run); the logins file is owner-only.

**Accepted, with the reason.**

| Item | Why it stays |
|---|---|
| Upload bodies may take up to 2 h, 30 s at most between two reads | Large projects over slow links; a slow sender holds one connection, within the per-address and global connection caps. Expose the server through an ingress with its own timeouts |
| Lines ended by a bare LF are accepted | RFC 9112 §2.2 allows it; the gateway and the pod use the same parser |
| Per-address limits see the ingress behind a proxy | Documented in [auth.md](auth.md), "Rate limits": size them for all clients or limit at the ingress |
| A login link can be opened in someone else's browser | The link is the requester's own login (60 s, single use); it grants nothing the requester does not have |
| Introspection is asked once per unknown opaque token | Answers are cached (4096 entries, 5 min at most); `--auth-failure-limit` bounds guessing |
| Archive names that differ only in non-ASCII case | Writes use `create_new`, so the second name fails instead of replacing the first |
| A link swapped into a workspace between check and use | Needs write access to the volume itself; the HTTP routes never create links |
| The metrics listener has no authentication | By design on its own port, for the cluster's scraper only ([kubernetes.md](kubernetes.md)) |

## Security review, 2026-12-23

Scope: what the server took in since the review above: embedding, model roles for readers, the
readers' viewer and its exports, the controller's gateway and its scope header, uploads over an open
session, read replicas, the control channel, the connectors a query may call (`crates/mcp/src/http*`,
`crates/auth`, `crates/view`, `crates/controller/src/gateway.rs`, and the connections of every
connector crate). Method: a reading of that code with [security.md](../dev/security.md) as the list,
then a test on loopback for each weakness, seen failing before its fix; and one table of the
workspace's routes asked by ten kinds of caller and every command by the readers
(`crates/mcp/tests/http_viewer/table.rs`), its answers checked one by one against
[auth.md](auth.md) and [embedding.md](../dev/embedding.md).

**Fixed.**

| Area | What was wrong | Now |
|---|---|---|
| Connectors | With `--allow-network`, an editor's query could connect to the machine that serves and be taken for it | No connector reaches the machine, its link or its cloud's metadata service, by any name, redirect or protocol; the operator names exceptions with `--connect-near` ([server-mode.md](server-mode.md#where-the-connectors-connect-2026-12-23)) |
| Readers | A reader was shown DAX query and TMDL script tabs an editor had not saved; over MCP, a reader could list the editors' steps, recoverable edits and selections, and stop everyone's queries | Unsaved tabs count as unsaved edits; those commands are refused to readers; a reader's `dax.cancel` stops their own queries |
| Readers under model roles | See records gave the text of hidden filters and of the model's formulas; such a reader could open a file with another file's data under it | Counts instead of texts; a file is opened with its own data only |
| Frames | A frame was told the names of the workspace's other reports and their pages, and could ask about them; it was told the service a thin report's model is on | Nothing outside the token's file is named, and asking gets one refusal |
| Rights that end | An event stream opened by a login or an API token stayed open after it ended; an owner ending every login left the links not opened yet | A stream looks at its login, token and grant every second; the links end too |
| Shared room | One identity could take all the login links, logins, page views and offered exports, one workspace the whole list of revoked embed tokens or the turn of every upload | Each has a share ([auth.md](auth.md), "Shares"); uploads take turns within a workspace |
| Memory | The images of closed views stayed in memory while the server ran | They go with the view |
| Caches | The images of a report were sent as cacheable by a proxy in between | `Cache-Control: private` |
| Gateway | A reader was told who edits a workspace; a caller was shown the cluster's error texts; a name that is no workspace's reached the address of a call to the cluster | Editors see grants, administrators the cluster's texts; such a name answers 404 before any call |

**Checked, holds.** Embed tokens: the signature is checked first and in constant time, nothing of an
unsigned payload is read, one workspace and one file, an allow-list of routes, exports refused unless
signed in; renewal messages are taken from the parent window at an allowed origin only, and answered
there only. Framing: `frame-ancestors 'none'` on every page but the embed page. Cookies: one
workspace, viewer and downloads only, never MCP, uploads nor a session's opening, and the owner's
routes only with the id and token of a page of their own. A page belongs to the identity that opened
it: 404 to any other. The gateway removes every copy of the scope and identity headers a client sends
and writes its own; the pod refuses what does not read back whole. File routes: attachments under a
sandboxing policy, paths as in the review above, 403 under model roles. Metrics and request logs: labels and
fields from fixed sets, no file name, user, token or model text. The font route: bounded answers, one
search at a time.

**Not looked at.** TLS, client certificates and OCSP (reviewed when they landed), the JWT checks
beyond their tests, the parsers of the connectors' protocols (fuzzed), the browser app beyond its
streams and its message listener, the Helm charts and manifests. Nothing was tried on a real cloud,
behind a real ingress or identity provider, or on Windows and macOS: what that leaves is in
[G436](../gaps-open.md#g436-the-servers-second-security-review-what-is-left-2026-12-23).

## Engine and API changes

| Change | Where | Stage |
|---|---|---|
| Workspace root + path resolution helper, applied to every path parameter | `engine` `Session`, `sandbox.rs`, the commands listed above | 1, done (`docs/dev/server-mode.md`) |
| Server-mode command policy (deny OS launch, optional deny refresh) | `engine` `Command` table | 1, done |
| Cancel flag checked with the evaluator deadline , render and save loops (done, G1103) | `engine` `preview_eval.rs`, `render.rs`, `save.rs` | 1 |
| Streamable HTTP transport, `2026-07-28` only (decision 7) (done) | `mcp` `http.rs` + `bicraft-http` (L0) | 1 |
| Viewer server mode: host allow-list, public origin, identity header and login cookie, no open route, private views, readers on saved files (done) | `mcp` `http/viewer.rs`, `http/readview.rs`, `engine` `snapshot_view`, `view` page | 2 |
| `bicraft-cli serve` subcommand: MCP + upload/download + probes + signal handling (done); viewer | `apps/bicraft-cli` | 1 |
| Upload/download endpoints (streamed, capped) (done) | `mcp` `http/files.rs`, `opc` `extract.rs` | 1 |
| Authentication (OIDC, trusted header, API tokens), workspace ACL with editor grants | `bicraft-auth` (L0), `mcp` `http.rs`, `serve` | 1, done (`docs/dev/auth.md`) |
| Reader and owner access levels, per-identity rate limits (done, `docs/dev/auth.md` "Roles", "Rate limits") | `bicraft-auth`, `engine`, `mcp` | 2 |
| Metrics endpoint, JSON logs, dashboard (done) | `mcp` `http/metrics.rs`, `http/reqlog.rs`, `deploy/grafana/` | 2 |
| Parallel reads on one session, optimistic concurrency (`expected_revision`) (done) | `engine` `shared.rs`, `call_scope.rs`, `preview_fork.rs`; `mcp` `http/rwgate.rs`, `tools.rs` | 2 |
| Progress notifications for open/save/render | `mcp`, `engine` | 2 |
| Process-wide memory cap across sessions (shared pods) | `engine` | 3 |
| Persisted aggregations (faster cold start) | `engine`, storage format | 3 |

## Staged plan

Estimates are focused engineering days, one person, including tests and docs; the Linux CI must pass
for each item (the server is Linux-first).

**Stage 1: internal MVP (~15 days).** One model per pod, one trusted team.

- Path sandbox and server-mode command policy (3 d). **Done** (lot 1, `feat/sandbox`; wired into
  `bicraft-cli serve` on `feat/wire`).
- `std` HTTP module extracted from `crates/view`; MCP Streamable HTTP, `2026-07-28` only
  (decision 7); cancel flag (5 d). **Done** (lot 2, `feat/mcphttp`).
- Authentication (OIDC resource server, trusted header, API tokens) and a minimal workspace ACL;
  non-loopback binding once configured. **Done** (`feat/auth`, `docs/dev/auth.md`).
- Viewer server mode (2 d). **Done** in stage 2 (`feat/viewer`).
- `bicraft-cli serve` with upload/download, `/healthz`, `/readyz`, SIGTERM handling (3 d). **Done**
  (`feat/serveops`, "Operating `bicraft-cli serve`"), with the idle close of workspaces.
- Dockerfile (scratch + musl binary), example manifests (Deployment, Service, PVC, Ingress with
  oauth2-proxy, NetworkPolicy), a kind/k3d smoke test in CI that opens a generated fixture over
  HTTP (2 d). **Done** (`feat/deploy`, `docs/dev/kubernetes.md`): the image, the Helm chart (one workspace
  per release; Ingress or HTTPRoute; NetworkPolicy and an optional Cilium FQDN policy), plain
  manifests, `cargo xtask deploy check` (in CI), `deploy smoke` (container-free) and `deploy
  kind-smoke` (kind + Helm).

**Stage 2: multi-user (~20 days).**

- Workspace controller: create, start, route, idle-stop, delete (8 d). **Done** (`feat/controller`,
  `docs/dev/kubernetes.md` "The controller"): CRD, reconciler, gateway with wake on request and idle
  scale to zero, admin API, chart, `cargo xtask deploy controller-smoke`. Leader election
  done 2026-12-23; several serving gateways are not.
- ACL and roles (readers done for MCP and files, `docs/dev/auth.md` "Roles"), viewer for readers
  (4 d). **Done** (`feat/roles`, `feat/viewer`).
- Metrics, JSON logs, dashboards (3 d). **Done** (2026-10-27, `feat/metrics`).
- Object-storage backend if chosen (3 d); progress notifications (2 d).

**Stage 3: production hardening (~20–30 days).**

- Security review and penetration test of the HTTP surface; fuzzing of the HTTP parser and the
  upload path (5 d). **Done** (2026-12-11) for the review, the fuzzing and a black-box run on
  loopback ("Security review, 2026-12-11"); an outside penetration test remains.
- Load tests at 100 M rows per pod, memory-limit tuning, musl vs glibc allocator measurement (5 d).
  **Started** (2026-12-11): `cargo xtask load` and a first run on a small model, two fixes and
  two connection flags (in the Helm chart too), the viewer's snapshot kept while nothing it shows
  changed ("Load tests"); 100 M rows, memory-limit tuning and the allocator remain.
- Certificate-bound access tokens (RFC 8705). **Done behind a proxy** (2026-12-12,
  `feat/serve-mtls-tokens`): a JWT or introspection answer with `cnf.x5t#S256` is accepted only
  with that client certificate, named by a trusted proxy in `X-Client-Cert-S256`;
  `--require-bound-tokens` refuses unbound OIDC tokens ([auth.md](auth.md), "Certificate-bound
  tokens"). **TLS served by the server itself** (2026-12-12, `feat/serve-tls`): `--tls-cert`,
  `--tls-key` (TLS 1.2 and 1.3, rustls with aws-lc-rs) and `--tls-client-ca` (optional client
  certificates, verified; their thumbprint feeds the bound-token check, the header is then
  ignored), the HTTP handlers over one connection type for TCP and TLS (`bicraft_http::Conn`).
  **Helm values** (2026-12-12, `chore/helm-tls-values`): `tls.*`, `auth.trustedProxy.certHeader`
  and `auth.requireBoundTokens`, off by default (default renders unchanged), probes on HTTPS with
  TLS; the controller chart has the two `auth` values ([kubernetes.md](kubernetes.md), "Values
  reference"). **Certificate reload** (2026-12-12, `feat/serve-tls-reload`): the TLS files are
  checked every 5 s by content hash, a changed good set serves new connections without a restart,
  a bad one keeps the previous certificate and is logged ([auth.md](auth.md), "Certificate renewal
  without a restart"). **TLS on the metrics port** (2026-12-12, `feat/serve-drawn-metrics-tls`):
  `--metrics-tls` (chart `metrics.tls`) puts the same acceptor on the metrics listener, reloads
  included; plain HTTP is then refused there, the default stays plain HTTP. **Revocation lists**
  (2026-12-12, `feat/serve-client-crl`): `--tls-client-crl` (chart `tls.clientCrl`), checked by
  rustls' client verifier with its default policy, reloaded with the certificate files
  ([auth.md](auth.md), "Revoked client certificates"). **Required client certificates**
  (2026-12-12, `feat/serve-require-client-cert`): `--tls-require-client-cert` (chart
  `tls.requireClientCert`) fails the handshake of a client without a certificate; the metrics
  listener answers the probes too, with the certificate optional, and the chart points both probes
  there ([auth.md](auth.md), "Required client certificates"). **OCSP** (2026-12-13,
  `feat/serve-client-ocsp`): `--tls-client-ocsp prefer|require` (chart `tls.clientOcsp`) asks the
  responder a client certificate names, inside the handshake, verifies and caches its signed answer
  ([auth.md](auth.md), "Client certificates checked by OCSP"). Left: logging why OCSP refused a
  certificate; OCSP for intermediate CAs and over HTTPS.
- Shared pods for small models with a process-wide cap (5–8 d).
- Persisted aggregations for cold start; read replicas for read-only reports (5–10 d). **Read
  replicas started** (2026-12-12, `feat/serve-read-replicas`): `bicraft-cli serve --read-only`
  (every caller a reader, nothing written, no lock, so N processes serve one folder) and the Helm
  chart's `server.readOnly` / `replicaCount` / `podDisruptionBudget`, checked by `cargo xtask
  deploy check`. The controller's `spec.readReplicas`
  since 2026-12-23 ("Read replicas of a workspace"). Left: persisted aggregations.
- Signed images, SBOM, backup and retention policies (2 d). **SBOM done** (2026-12-11): `cargo
  xtask sbom` writes a CycloneDX 1.5 bill of materials of the shipped binaries' crates, with
  licences, purls and `Cargo.lock` checksums, the same bytes on every run
  ([checks.md](../dev/checks.md#assets-and-dependencies)); release.yml does not attach it to releases yet.
  Image signing is not done: it needs a signing key (or a keyless identity) that the operator
  owns and a registry to push to, and no image is published today ([kubernetes.md](kubernetes.md),
  "Not done yet"). Backup and retention policies remain.

## Open questions for the user

1. **Where will it run, and whose data?** Your own cluster (on-premise, a cloud account you
   control) or a client's? Client data must never leave its owner's control: who approves each
   environment?
2. **Storage**: PVC per workspace, or object storage? Retention after a workspace closes?
3. **Users**: an internal team (stage 1 is enough) or external clients (stages 2–3, multi-tenant)?
   Which identity provider (Entra ID, Google, Keycloak)?
4. **Who drives it**: remote agents over MCP only, humans in the viewer only, or both? A
   browser-based editor is out of scope today (the viewer never writes the project).
5. **Model sizes** expected: mostly under 10 M rows (shared pods pay off) or up to 100 M+ (one pod
   each, 6–8 GB)?
6. **Databricks refresh** in the cluster: allowed (outbound egress, a token per workspace) or off?
7. **Protocol era**: which MCP clients must connect (some may only speak `2025-06-18`/`2025-11-25`
   sessions)?
