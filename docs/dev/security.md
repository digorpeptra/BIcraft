# Security

What BIcraft protects, from whom, how, and what it leaves to others. Read it before you touch a reader, an expression, a connector or a route of
the server. A hole is reported privately: [SECURITY.md](../../SECURITY.md).

A sentence of this page that stops being true is a fault: correct it with the change that made it false.

## What is protected

| What | Where it is |
|---|---|
| The user's files and data | on disk, in a server's workspace, in memory, in temporary files |
| Passwords, keys and tokens | in the session's memory; remembered sign-ins in the Windows Credential Manager, else in files only their owner reads; on a server, the hashes of its API tokens, its sign-in settings and its login cookies |
| The sessions and data of a server's other users | each workspace's session, views, copies for readers, recovery notes |
| The computer | the user's account, or the server's machine or pod |

## A hostile file

Every file is hostile ([AGENTS.md](../../AGENTS.md) §3).

- Code that is not a test never panics: the clippy lints at each crate's root refuse the calls that do, and `unsafe` is forbidden in the workspace. A command that crashes all the same becomes
  an error and the session stays (`Session::execute`); `crates/engine/tests/hostile_params.rs` tries every command with hostile parameters.
- What is allocated from a size the file gives is capped, and recursion is bounded. Decompressors cap what they write.
- Every reader is fuzzed ([checks.md](checks.md)).
- An archive is read by `bicraft_opc::for_each_zip_entry` only: it refuses encrypted entries, links, special files and names that leave the folder, and caps entries, bytes and expansion.
- A project cannot point outside its folder: `bicraft_pbip::locate` picks child folders and does not follow `datasetReference.byPath`.
- A report reads no file of the computer until its user allows the folder shown (`crates/ui/src/file_access.rs`), and forgets it when the report closes.

**Left open.** A large legal model still makes BIcraft work hard. A server bounds its memory ([memory and files](memory-and-files.md)).

## A hostile expression

- DAX runs in BIcraft's own engine: no access to the computer, a time (`MAX_TIMEOUT_MS`), a count of rows visited (`MAX_WORK`) and, when set, a memory limit.
- M is capped by `bicraft_data::Limits`: size of the text, rows, columns, depth, steps, time.
- `File.Contents` and `Folder.Files` read under the session's `data_root` only; without one, nothing.
- A connector runs only when the caller names its family in `allow_connectors`, even under `try`. A reader may not name any; on a server nobody may, unless it was started with the network allowed.
- Scripts (`Python.Execute`, `R.Execute`) run with the user's own interpreter and rights, only when their family is named, never on a server ([scripts](../formats/scripts.md)).
- The privacy firewall always runs. Levels are kept for the user, outside the file, so a file cannot choose them; its option to ignore them waits for the user's yes
  ([data sources](../formats/data-sources.md)).

**Left open.** The firewall follows steps, not single values.

## A hostile source, or somebody on the way

- TLS is rustls, with the bundled Mozilla roots, the system's certificates (`BICRAFT_SYSTEM_CERTIFICATES=0` leaves them out) and those of `BICRAFT_CA_FILE`. Every client is made by
  `crates/env/src/authority.rs`; `apps/bicraft-cli/tests/own_authority.rs` fails on one made another way.
- What a source answers is hostile too: each protocol's reader is fuzzed.
- A credential goes only to the addresses it was stored for, and never follows a redirect elsewhere. A caller's own token is never passed on to a source.

**Left open.** A source sees the queries and credentials meant for it, and may answer falsely.

## A hostile custom visual

BIcraft never runs a custom visual's JavaScript: it draws a placeholder. Importing a `.pbiviz` is capped, and its identifier cannot leave `CustomVisuals/`. BIcraft's own visuals ask Power BI for no
privilege. Pictures the viewer serves carry a sandboxing `Content-Security-Policy`.

**Left open.** A visual inside a file that BIcraft writes runs in Power BI under Power BI's rules.

## The caller of the command line or of MCP

`bicraft-cli` and `bicraft-cli mcp` on stdio have the rights of the user who starts them, by design: run an agent under an account, a container or a folder that limits it.

`bicraft-cli serve --root DIR` confines its callers ([server mode](server-mode.md)):

- each path is resolved under the workspace; every other way to write a path is refused, links that leave it too;
- the commands that start a program or hold credentials for everyone are refused (`ServerPolicy::denied` in `crates/engine/src/commands.rs`);
- with the network allowed, a query still reaches neither the server's own machine, nor its link, nor a cloud's metadata service, whatever name or redirect leads there; the operator names the
  exceptions (`--connect-near`);
- no answer names a folder of the server; bodies, connections, views, memory, time and batches are capped.

**Left open.** BIcraft must be the only writer of a workspace's folder: between a check and its use, another process could change it. A company's private addresses are not refused, since its databases
are there: narrow them with a firewall or a `NetworkPolicy`.

## The other users of a server

- Each request is authenticated before a workspace is looked for ([sign-in and rights](auth.md)). Without any way to sign in, `serve` listens on loopback only.
- A closed workspace answers 404, as one that is not there.
- A command changes something unless it says otherwise: a new one is never open to readers by accident.
- Readers see saved files, never an editor's unsaved work, and are told nothing of what others do.
- A reader's model roles come from the operator's grants or a signed embed token, never from the reader. Results are kept apart for each set of roles.
- A right that ends is felt by what is already open, at the next request, or within a second on an open stream.
- What identities share (login links, views, exports waiting) has a share for each, so that none takes it all.
- Every page refuses to be framed, but the embed page, by the operator's sites only ([embedding](embedding.md)).

### Who may do what

`crates/mcp/tests/http_viewer/table.rs` asks every route as every caller, and every command as every reader. A new route or command changes that test and this table together.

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

### Behind the workspace controller

The gateway passes the model roles to the workspace's pod ([gateway](kubernetes.md#the-gateway)).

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

**Left open.** A reader whose grant names no role has no row-level security. Rate limits and quotas are off until the operator sets them (`--rate-limit`, `--auth-failure-limit`, `--workspace-quota`), and each
process counts its own.

## Attacks on a server, each with its test

A new way in is a new row and a new test. A name alone is a test of `crates/mcp/tests/`; the others say their crate. The newest are in `crates/mcp/tests/http_attack.rs`, over real sockets.

### Requests

| Attack | What meets it | Tests |
|---|---|---|
| Two lengths, a list, a sign, a hexadecimal or an endless length; chunks, alone or with a length; two `Host` lines; a folded header, a bare return, a NUL; another request after the body; a body cut short | 400, 411 or 413, nothing written, one answer for one connection | `requests_that_disagree_with_themselves_write_nothing`, `origin_host_body_and_malformed_requests`; `bicraft-http`: `head_parsing_and_unique_headers`, `control_bytes_in_a_header_value_are_refused` |
| Random damage | the server goes on | `hostile_requests_never_crash`; `bicraft-http`: `hostile_heads_never_crash`; the `http_request` fuzz target |
| A head sent a byte at a time, in the clear or inside one TLS record | the head's deadline, 10 s, bounds the whole head | `thousands_of_connections_are_let_go`, `a_record_that_dribbles_in_ends_at_the_deadline` |
| A TLS handshake that stalls | its own deadline; others are served meanwhile | `a_stalled_handshake_times_out_without_holding_up_others` |
| An answer taken a few bytes at a time, or never | a client that keeps the server waiting for more than 30 s in all must take 4 KiB for each second more, else it is let go | `bicraft-http`: `a_client_that_takes_an_answer_too_slowly_is_let_go` |
| Thousands of connections | the caps, in all and per address (an IPv6 client by its /64); 503 beyond | `thousands_of_connections_are_let_go`; `bicraft-http`: `accept_loop_caps_and_stops`, `connection_caps`, `ipv6_clients_are_capped_per_64_prefix` |
| Tool calls piled up on a workspace | its queue is bounded; the other workspaces go on | `a_full_queue_answers_503`, `workspaces_run_in_parallel_and_reads_of_one_workspace_too` |
| The same through the controller's gateway | the same rule, on what the gateway sends the client | `bicraft-controller`: `a_client_that_takes_an_answer_too_slowly_is_let_go` |
| Bodies and uploads too large | refused by their length, before they are read | `origin_host_body_and_malformed_requests`, `upload_size_cap` |

### Paths and names

| Attack | What meets it | Tests |
|---|---|---|
| `..` in every spelling: percent-encoded once, twice, in overlong or full-width UTF-8, with `\`, `;`, a control character; absolute, drive, UNC, device and `/proc` paths; on the files, the viewer's routes and as a workspace's name | decoded once, then one check for every route and command | `no_spelling_of_a_path_leaves_the_workspace`, `hostile_paths_are_refused`, `tool_paths_cannot_leave_the_workspace`; `bicraft-engine`: `every_declared_path_parameter_refuses_every_class` |
| Links inside the workspace, to a file, a folder, nothing, or from deep inside a project | refused once resolved; an upload makes none | `hostile_paths_are_refused`, `zipped_projects_are_extracted_safely`; `bicraft-engine`: `links_leaving_the_root_are_refused`, `project_folders_linked_out_of_the_root_are_refused` |
| A workspace's name that is a link to another | 404 | `workspaces_cannot_reach_each_other` |
| Names with line breaks, escapes or other control characters | no file has one: refused in a path, a command's parameter and an archive | `hostile_names_stay_names`; `bicraft-opc`: `hostile_names_are_refused` |
| Names with quotes, markup or a second `filename=` | one quoted ASCII name and one encoded name; downloads are attachments in a sandbox | `hostile_names_stay_names` |
| Client text in the request log | it carries none: fixed words and numbers, a JSON object a line | `hostile_names_stay_names`, `the_json_log_never_carries_model_data` |
| Markup in a report's or a model's texts, in the pages | written as text only; the page has no way to write markup | `bicraft-view`: `no_html_injection_sinks`; `bicraft-engine`: `the_html_is_one_file_that_loads_nothing` |
| A formula in an exported CSV: in a value, a header, or what a format string writes around a number | a leading `'` | `exported_csv_holds_no_formula` |
| The same in cells copied from the app as a table | a leading `'`; one cell alone is copied as it is | `bicraft-ui`: `a_copied_row_holds_no_formula`, `a_copied_table_runs_nothing_in_a_spreadsheet` |

### Who asks

| Attack | What meets it | Tests |
|---|---|---|
| Tokens of another workspace, expired, altered, signed with another key, with `alg: none`, revoked | refused, with a reason that tells nothing | `embed_tokens_are_refused_when_forged_expired_or_out_of_scope`, `an_owner_revokes_an_embed_token_and_its_views_close`, `api_tokens_and_the_acl`; `bicraft-auth`: `signatures_and_algorithms`, `times_are_checked_with_leeway`, `issuer_and_audience` |
| A token taken from who it was bound to | the client certificate must match | `bound_tokens_need_the_matching_client_certificate` |
| A login link used twice or late, a cookie planted before the login, guessed, cut or tried on another workspace, on MCP or for a write | the link serves once; the cookie is made at the login, 256 random bits, for one workspace's viewer | `a_planted_or_guessed_login_opens_nothing`, `browser_login_with_a_one_time_url`, `a_login_ends_with_the_api_token_it_came_from` |
| Another identity's view | 404, as one that never was | `private_views_and_readers_see_saved_files`, `a_frame_reaches_no_other_report` |
| Sign-in attempts by the thousand | 429 per address when the operator sets `--auth-failure-limit`, before a credential is read | `rate_limits_answer_429_with_retry_after`; `bicraft-auth`: `forced_refetches_are_rate_limited` |
| Another site: a form, an image, a frame or a script that asks in a signed-in browser's name | the page's token, `Origin` and `Sec-Fetch-Site` on what changes something; a page is made only for a tab of its own, so nobody's open views are pushed out | `another_site_makes_no_view_no_link_and_no_file`, `csrf_and_origin_checks_on_interactions` |
| Framing | `frame-ancestors 'none'`, but the embed page's at the operator's origins | `only_the_embed_page_may_be_framed_and_only_by_the_allowed_origins` |
| Another name for the server (DNS rebinding) | the `Host` allow-list | `origin_host_body_and_malformed_requests`, `loopback_servers_refuse_other_addresses` |

### Files and expressions

| Attack | What meets it | Tests |
|---|---|---|
| Archives that swell, hold thousands of entries, or declare them; links and special files in them; thousands of end records | caps on what is really decompressed; the directory is read under a budget, and once | `zipped_projects_are_extracted_safely`; `bicraft-opc`: `caps_count_real_bytes`, `a_huge_directory_is_refused_before_it_is_read_whole`, `a_declared_count_past_the_cap_is_refused_before_the_archive_is_opened`, `an_archive_with_many_directory_ends_is_read_once_for_all` |
| A PBIX whose parts swell, a `model.bim` of millions of tiny objects | on a server, a package's parts in memory take a quarter of the memory limit at most, and the texts of a model and a report half of it once read | `files_that_swell_are_refused` |
| Pictures: a header of 100,000 × 100,000, an SVG of a few hundred bytes that asks for hours or for all the memory, or that names a file | not drawn | `bicraft-render`: `huge_png_header_is_refused`, `svgs_that_ask_for_too_much_are_not_drawn`, `svg_references_outside_the_bytes_are_not_read` |
| DAX that never ends or fills the memory: long texts searched, replaced and joined, products of tables | the time cap holds inside a text function too; what a query allocates counts against the memory limit | `expressions_without_end_end`, `server_caps_on_dax_timeouts_and_batches` |
| Power Query: endless recursion, lists of billions, joins that multiply, texts and binaries that swell | depth, steps, time; what a query allocates counts against the memory limit | `expressions_without_end_end`; `bicraft-data`: `recursion_and_step_caps`, `decompression_is_capped` |
| A disk filled by uploads, archives, exports, copies, new projects and edits left for recovery | the workspace's quota (`--workspace-quota`), when the operator sets one; the open file can still be saved | `a_workspace_does_not_fill_the_disk`, `a_full_workspace_still_saves`; `bicraft-env`: the tests of `quota.rs` |
| Commands that go on for ever: exports, renders, refreshes, conversions, a batch of slow queries | the time of a call; nothing half written, the workspace free again | `commands_without_end_end`, `long_work_within_its_time_is_done` |
| Regular expressions | an automaton, no backtracking; the best-practice rules count its work, for a rule and for a whole rule file | `expressions_without_end_end`; `bicraft-bpa`: `step_budget_stops_runaway_patterns_and_rule_files` |
| A caller who goes away | its query stops | `closing_the_stream_cancels_a_long_query` |
| A source that leads back to the server, its link or its cloud's metadata service, by name, redirect, protocol or an IPv4 address inside an IPv6 one | the addresses resolved are checked, and only they are connected to | `an_editors_query_cannot_pass_for_the_proxy`, `connectors_keep_off_the_machine_that_serves`; `bicraft-data`: `near_is_the_machine_its_link_and_the_metadata_services`, `every_connector_connects_under_the_rule` |

What a query allocates is the growth of the process beyond what is reserved (`bicraft_mem::Watch`), so two queries at once each count both: they are refused early rather than late. Only a server sets this
(`HttpServer::start`). What is left is in [G568](../gaps-open.md#g568-a-server-attacked-by-its-own-tests-what-is-left-2026-12-24).

## Other programs of the same computer

The control channel ([interface](interface.md)) and the viewer's relay are off until asked for. The channel listens on `127.0.0.1` only, wants a token made at each start and compared in constant time, and refuses
HTTP so that a web page cannot reach it. Token files are for their owner only (`bicraft_http::write_owner_only`). The local viewer checks `Host`, its token, `Origin` and `Sec-Fetch-Site`.

Tokens and passwords hide themselves from `Debug`, and never reach an answer, a log or the recovery notes ([sign-in](sign-in.md)).

**Left open.** A program that runs as the same user can read these files, the Credential Manager and BIcraft's memory.

## The supply chain

- Dependencies come from crates.io only, under the licences `deny.toml` lists; a known vulnerability fails the `deny` job.
- Builds use `Cargo.lock`. A release has `SHA256SUMS` and a bill of materials (`cargo xtask sbom`; [releasing](releasing.md)).
- Third-party code and assets are listed in [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) and [ATTRIBUTION.md](../../ATTRIBUTION.md).

**Left open.** The programs and the container image are not signed.

## Not covered

- **No sandbox around the process**: BIcraft's own checks are the limit. A container or a service account is the operator's.
- **Secrets stay in memory** for the session's life and are not wiped: they can reach the swap or a crash dump.
- **The network around a server** (ingress, certificates, isolation, backups) is the operator's. The chart sets safe defaults and does not enforce them.
- **Power BI Desktop and Microsoft's services**: report their problems to Microsoft.

The story and the reviews: [threat model](../history/threat-model.md), [attacks](../history/server-attacks.md).
