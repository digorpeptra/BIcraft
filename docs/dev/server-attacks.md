# A server under attack

Status: 2026-12-24 (G568). What an attacker of `bicraft-cli serve` on the open internet can try, what
meets it, and the test that tries it. The attacks new in this lot are in
`crates/mcp/tests/http_attack.rs`, over real sockets, and beside the code they are about; the others were
there before and are named so that none is written twice. Who may do what is another table, asked by a
test of its own ([threat-model.md](threat-model.md), "Other users of server mode"); the reviews that found
what is proved here are in [web-deployment.md](../server/web-deployment.md#security-review-2026-12-23).

A test's name alone means `crates/mcp/tests/`; the others say their crate.

## Requests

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

## Paths and names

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

## Who asks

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

## Files and expressions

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

## What is counted, and where not

What an evaluation allocates is the growth of the process beyond what is reserved
(`bicraft_mem::Watch`), looked at every few milliseconds and before a large list is made. Two evaluations at
once each count both, so they are refused early rather than late. Linux tells the process' resident memory
in a file; on macOS the same, and on Windows the memory committed, are read through the `memory-stats` crate.
A server sets this
(`HttpServer::start`); the desktop app and the command line, whose expressions are their own user's, do not.

What is left is in [G568](../gaps-open.md#g568-a-server-attacked-by-its-own-tests-what-is-left-2026-12-24).
