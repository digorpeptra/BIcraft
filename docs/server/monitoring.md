# Watching the server

The server writes a log and gives figures to Prometheus. Neither carries a formula, a figure of a report, a file's name, a
token or a person's name.

- [The log](#the-log)
- [The figures](#the-figures)
- [What to look at](#what-to-look-at)
- [Every series](#every-series)
- [The controller](#the-controller)

## The log

It goes to standard error. By default it tells events in words: the start, a sign-in that fails, a stop. `--log-format json`
writes a JSON object a line, and one line for each request:

```json
{"ts": "2026-10-27T08:15:02.123Z", "level": "info", "event": "request", "route": "mcp", "method": "POST",
 "workspace": "shop", "caller": "token", "rpc": "tools/call", "tool": "evaluate_dax_query",
 "command": "dax.evaluate", "status": 200, "outcome": "ok", "duration_ms": 12.345, "bytes_in": 312, "bytes_out": 845}
```

| Field | Holds |
|---|---|
| `route` | `mcp`, `files`, `view`, `resource_metadata`, `other` |
| `workspace` | the name of its folder |
| `caller` | how they signed in, never who: `token`, `oidc`, `proxy`, `local` (nobody signs in), `unauthenticated`, `none` |
| `rpc`, `tool`, `command` | what was asked, from a fixed list of words; `view` names the kind of page request |
| `status`, `outcome`, `error` | the HTTP status; `ok`, `error`, `refused` (their rights), `rejected`, `cancelled`, `closed`; the kind of error |
| `duration_ms`, `bytes_in`, `bytes_out` | from the request's first line to the last byte of the answer |

Who did what is in your identity provider's own log: the server leaves names out on purpose.

## The figures

```sh needs-server
bicraft-cli serve --root reports --metrics-listen 127.0.0.1:9090
curl http://127.0.0.1:9090/metrics
```

**This port asks for no sign-in.** Bind it to an address only your Prometheus reaches. It also answers `/healthz` and
`/readyz`, and nothing else. `--metrics-tls` puts the server's certificate on it. `--metrics-workspace-label` adds series
for each workspace, by its folder's name.

A Grafana dashboard is ready in [`deploy/grafana/`](../../deploy/grafana/). On Kubernetes, the chart of a workspace turns all
this on ([Kubernetes](kubernetes.md)). [The controller](#the-controller) has figures of its own, and its workspaces give those below.

## What to look at

| When | It says | Then |
|---|---|---|
| `bicraft_viewer_reads_waiting` is above 0 most of the time | readers wait in line | more cores and `--max-concurrent-reads`, or a second server |
| `bicraft_queue_rejections_total` grows | agents are told "busy" | fewer agents at once on a workspace; a longer `--queue` only makes them wait longer |
| `bicraft_memory_reserved_bytes` stays near `bicraft_memory_limit_bytes` | data goes to disk, answers slow down | more memory |
| `bicraft_memory_refused_total` grows | questions do not fit | the same, or lighter questions |
| `bicraft_viewer_copy_busy_total` grows | readers of several files share too few copies | `--viewer-copies` |
| `bicraft_draining` is 1 | the server is stopping | |

## Every series

| Series | Kind | Labels and meaning |
|---|---|---|
| `bicraft_http_requests_total` | counter | `route`, `code` |
| `bicraft_http_request_duration_seconds` | histogram | `route` |
| `bicraft_http_request_bytes_total`, `bicraft_http_response_bytes_total` | counter | `route` |
| `bicraft_http_requests_in_flight`, `bicraft_http_connections_open` | gauge | |
| `bicraft_command_duration_seconds` | histogram | `command`: opening is `file.open`, saving `file.save` and `file.save_as` |
| `bicraft_commands_total` | counter | `command`, `outcome` |
| `bicraft_queue_wait_seconds`, `bicraft_write_lock_wait_seconds` | histogram | the wait of a call; of a change behind the running reads |
| `bicraft_tool_calls_queued`, `bicraft_tool_calls_running` | gauge | |
| `bicraft_queue_rejections_total` | counter | calls told "busy" |
| `bicraft_concurrent_reads`, `bicraft_viewer_reads_waiting` | gauge | reads running; reads in line |
| `bicraft_revision_conflicts_total` | counter | calls refused because the session had moved |
| `bicraft_workspaces_open`, `bicraft_workspaces_max` | gauge | |
| `bicraft_workspace_idle_closes_total`, `bicraft_workspace_reopens_total`, `bicraft_workspace_reopen_failures_total` | counter | |
| `bicraft_memory_limit_bytes`, `bicraft_memory_reserved_bytes`, `bicraft_memory_peak_reserved_bytes` | gauge | |
| `bicraft_memory_reserved_class_bytes` | gauge | `class`: `kept`, `query`, `background`, `io` |
| `bicraft_memory_evictions_total`, `bicraft_memory_refused_total` | counter | |
| `bicraft_memory_running_queries`, `bicraft_process_resident_bytes` | gauge | |
| `bicraft_spill_files`, `bicraft_spill_bytes` | gauge | what is on disk for want of memory |
| `bicraft_aggregation_builds_running`, `bicraft_aggregation_builds_total` | gauge, counter | the second has `result`: `built`, `stopped` |
| `bicraft_secured_states`, `bicraft_secured_state_bytes` | gauge | the rows kept apart for model roles |
| `bicraft_secured_state_builds_total`, `bicraft_secured_state_evictions_total` | counter | |
| `bicraft_viewer_copies_open`, `bicraft_viewer_copy_bytes` | gauge | copies of saved files for readers |
| `bicraft_viewer_copy_loads_total`, `bicraft_viewer_copy_load_failures_total`, `bicraft_viewer_copy_busy_total` | counter | |
| `bicraft_viewer_views_open`, `bicraft_viewer_logins_open` | gauge | open pages; browsers signed in |
| `bicraft_viewer_pages_total`, `bicraft_viewer_interactions_total` | counter | |
| `bicraft_viewer_snapshots_total` | counter | `source`: `built`, or `kept` and given again |
| `bicraft_document_views_open`, `bicraft_document_views_max` | gauge | files open in tabs of their own; the first has `mode`: `edit`, `read` |
| `bicraft_recovery_journals`, `bicraft_recovery_journal_bytes` | gauge | unsaved work kept |
| `bicraft_control_requests_total`, `bicraft_control_request_errors_total` | counter | requests of agents to open windows |
| `bicraft_draining`, `bicraft_build_info`, `bicraft_start_time_seconds` | gauge | the second has `version` |

With `--metrics-workspace-label`, for 1,024 workspaces at most, each with `workspace`: `bicraft_workspace_tool_calls_total`,
`bicraft_workspace_tool_call_seconds_total`, `bicraft_workspace_document_views_open`,
`bicraft_workspace_recovery_journals`, `bicraft_workspace_secured_states`, `bicraft_workspace_secured_state_bytes`, and
`bicraft_workspace_storage_bytes` when `--workspace-quota` is set.

## The controller

`--set metrics.enabled=true` on the chart of [the controller](controller.md) opens port 9090 on the controller and on every workspace
pod, without sign-in. `metrics.scrapeFrom` says who may read it: name your Prometheus there, or any pod of the cluster may. Each
pod gives the series above; `bicraft-cli controller --metrics-listen` those below. None names a workspace or a person.

| Series | Kind | Labels and meaning |
|---|---|---|
| `bicraft_gateway_requests_total` | counter | `route`: `workspace`, `api`, `sign_out`, `probe`, `other`; `code`: what the caller was sent, by the controller or by the pod (401: nobody signed in; 404: also a workspace they may not open) |
| `bicraft_gateway_connections_open`, `bicraft_gateway_connections_max` | gauge | |
| `bicraft_gateway_connections_refused_total` | counter | too many at once, in all or from one address |
| `bicraft_gateway_page_streams_open` | gauge | pages open, for the most part |
| `bicraft_controller_leading` | gauge | 1 for the one that works, of [two](controller.md#two-controllers) |
| `bicraft_controller_workspaces` | gauge | `phase`: `Idle`, `Starting`, `Running`, `Failed` |
| `bicraft_controller_pods` | gauge | `part`: `main`, `read`; `state`: `wanted`, `ready` |
| `bicraft_controller_wakes_total` | counter | workspaces started for a request |
| `bicraft_controller_passes_total`, `bicraft_controller_faults_total` | counter | looks at the cluster; what it refused |
| `bicraft_controller_build_info`, `bicraft_controller_start_time_seconds` | gauge | the first has `version` |

`bicraft_gateway_connections_refused_total` that grows behind an ingress: raise `controller.maxConnectionsPerAddress`. Pods wanted and
not ready for minutes: `kubectl get bws` says why.
