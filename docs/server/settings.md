# Every setting of the server

One table for each subject. An option of `bicraft-cli serve` is given on the command line; many also have a variable. Lists add up,
and otherwise the option counts before the variable, the variable before [the settings file](auth.md#the-settings-file). An option
given twice counts as given last, unless it says **several**. `bicraft-cli serve --help` lists them all.

- [Where and what](#where-and-what)
- [People and rights](#people-and-rights)
- [Certificates](#certificates)
- [The network of the queries](#the-network-of-the-queries)
- [Limits](#limits)
- [People reading](#people-reading)
- [What is kept](#what-is-kept)
- [Watching and stopping](#watching-and-stopping)
- [Memory and processors](#memory-and-processors)
- [Fixed limits](#fixed-limits)

## Where and what

| Setting | Default | What it does or protects |
|---|---|---|
| `--root DIR` | needed | the folder of the workspaces, one for each subfolder; nothing outside it can be reached |
| `--listen IP:PORT` | `127.0.0.1:7878` | the address that answers; any but the computer's own needs a way to sign in and a name below |
| `--public-url URL`, `BICRAFT_PUBLIC_URL` | none | the address people use, without a path; clicks from another are refused |
| `--allow-host HOST`, `BICRAFT_ALLOWED_HOSTS` | the public address' | several: other names answered; stops a foreign site that points its name at your server |
| `--allow-origin ORIGIN` | none | several: web pages of other sites that may call the agents' address; agents need none |
| `--read-only` | off | everyone a reader, nothing written under `--root` ([more](server-mode.md#a-read-only-server)) |

## People and rights

| Setting | Default | What it does or protects |
|---|---|---|
| `--api-tokens FILE`, `BICRAFT_API_TOKENS_FILE` | none | the [tokens](auth.md#tokens), as SHA-256 |
| `--oidc-issuer URL`, `BICRAFT_OIDC_ISSUERS` | none | several: a [provider](identity-providers.md) whose tokens are accepted |
| `--oidc-audience AUD`, `BICRAFT_OIDC_AUDIENCES` | the server's address | several: whom its tokens may be made for |
| `--oidc-scope S`, `BICRAFT_OIDC_SCOPES` | none | several: scopes its tokens must have |
| `--trusted-proxy CIDR`, `BICRAFT_TRUSTED_PROXIES` | none | several: the only addresses whose sign-in headers are believed |
| `--proxy-user-header H`, `--proxy-email-header H`, `--proxy-groups-header H` | `X-Forwarded-User`, `-Email`, `-Groups` | the names of these headers |
| `--grant WHO=WORKSPACES`, `BICRAFT_AUTH_GRANTS` | none | several: editors. Without a grant a workspace is closed |
| `--reader-grant WHO=WORKSPACES[:ROLES]`, `BICRAFT_AUTH_READER_GRANTS` | none | several: readers, held to model roles if named |
| `--owner-grant WHO=WORKSPACES`, `BICRAFT_AUTH_OWNER_GRANTS` | none | several: owners |
| `--auth-config FILE`, `BICRAFT_AUTH_CONFIG` | none | all of this in [a file](auth.md#the-settings-file) |
| `--embed-origin ORIGIN`, `BICRAFT_EMBED_ORIGINS` | none | several: sites that may [frame a report](embedding.md); no other page can be framed |
| `--embed-secret-file FILE`, `BICRAFT_EMBED_SECRET_FILE` | none: no embed token | the secret that signs them, 32 bytes at least |
| `--rate-limit N[:B]` | **off** | requests a minute for each person, `B` in one go |
| `--auth-failure-limit N[:B]` | **off** | failed sign-ins a minute for each address |

In a variable, grants are separated by `;` or a space, other lists by a comma or a space.

## Certificates

Explained in [certificates](certificates.md).

| Setting | Default | What it does or protects |
|---|---|---|
| `--tls-cert FILE`, `--tls-key FILE` | none: plain HTTP | HTTPS on the server's port; without it or a proxy, tokens cross the network in clear |
| `--tls-client-ca FILE` | none | asks clients for a certificate of these authorities |
| `--tls-require-client-cert` | off | refuses clients without one |
| `--tls-client-crl FILE` | none | several: lists of certificates taken back |
| `--tls-client-ocsp off\|prefer\|require` | `off` | asks the authority whether one was taken back |
| `--require-bound-tokens` | off | refuses a provider's token that is not tied to a certificate |
| `--proxy-cert-header H` | `X-Client-Cert-S256` | where a trusted proxy says the client's certificate; empty: nowhere |
| `--metrics-tls` | off | HTTPS on the port of the figures |
| `BICRAFT_CA_FILE` | none | your company's own authorities, trusted besides the others |

## The network of the queries

| Setting | Default | What it does or protects |
|---|---|---|
| `--allow-network`, `BICRAFT_SERVER_NETWORK=1` | **off** | queries may read databases and the web, [but not the server's own machine](server-mode.md#the-network-closed) |
| `--connect-near IP:PORT` | none | several: an exception to that, such as a database on the same machine |
| `--proxy URL`, `BICRAFT_PROXY`; `--no-proxy HOSTS`, `BICRAFT_NO_PROXY` | `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY` | the [proxy](../guide/proxy.md) of web requests; `--proxy none` for none |
| `BICRAFT_PROXY_USER`, `BICRAFT_PROXY_PASSWORD` | none | its sign-in, never on the command line |
| `--proxy-resolves` | off | the proxy looks names up: only if it refuses its own machine and its cloud's metadata itself |
| `BICRAFT_DATABRICKS_TOKEN` and the like | none | the accounts of the sources, used for every editor |
| `BICRAFT_DATABRICKS_EXTERNAL_LINKS=1` | off | results over 25 MB, which come from another address |

## Limits

What happens past each is in [what a session may reach](server-mode.md#limits-on-time-memory-and-disk).

| Setting | Default | What it does or protects |
|---|---|---|
| `--memory-limit SIZE`, `BICRAFT_MEMORY_LIMIT` | two thirds of the memory but for 256 MB, else 4 GB | the machine; a server always has one |
| `--max-dax-timeout SECS` | 120 (600 at most) | the others, from a long question |
| `--max-command-time SECS` | 600 | the same, for a call or a batch |
| `--max-refresh-time SECS` | 7200 | the same, for a refresh |
| `--max-batch N` | 500 | the commands of one batch |
| `--workspace-quota SIZE` | none | the disk, from one workspace |
| `--max-upload-bytes N` | `4G` | the disk, from one file |
| `--max-body-bytes N` | 8 MB | the memory, from one request |
| `--queue N` | 8 | calls running and waiting on a workspace |
| `--max-connections N` | 128 | connections open at once; half at most for open pages |
| `--max-connections-per-address N` | 32 | the same for one address: raise it behind a proxy |

## People reading

| Setting | Default | What it does or protects |
|---|---|---|
| `--no-viewer` | pages on | no page for people: agents and files only |
| `--max-concurrent-reads N` | 4 | questions running at once on a workspace |
| `--max-waiting-reads N` | 64 | those in line behind them |
| `--viewer-copies N` | 1 | saved files kept in memory for readers |
| `--max-viewers N` | 256 | open pages of a workspace; past it the oldest asks to be loaded again |
| `--max-views-per-user N`, `--max-views N` | 8, 32 | files open in tabs of their own, for a person and for a workspace; an editor's is a model in memory |
| `--view-idle SECS` | 1800 | closes such a tab when unused; four times later with unsaved work |
| `--lang TAG` | English | the report's words for a reader whose browser says nothing |
| `--font-dir DIR`, `BICRAFT_FONT_DIRS` | the system's | several: fonts for characters the page lacks, Chinese or Japanese for instance |
| `--ui html\|egui` | `egui` | `html` gives the page of older versions, soon removed |
| `--viewer-control` | off | lets an editor's agent drive that editor's own open page ([more](../agents/mcp.md#an-agent-and-the-window)) |
| `--viewer-control-file FILE`, `BICRAFT_VIEWER_CONTROL_TOKEN` | a file of the server's user | the second secret this needs: where it is written, or its text |

## What is kept

| Setting | Default | What it does or protects |
|---|---|---|
| `--recovery-dir DIR`, `BICRAFT_RECOVERY_DIR` | none | unsaved work, written as it is made; outside `--root` |
| `--allow-autosave` | off | the app may save projects by itself |
| `--viewer-logins-dir DIR` | none: lost at a restart | sign-ins of browsers, embed tokens made and ended, what readers left; outside `--root` |
| `--idle-timeout SECS` | off | closes a workspace nobody uses |
| `BICRAFT_AGG_CACHE` | none | a folder for the sums made, found again at the next start |
| `BICRAFT_CHECKED_FILES` | none | a folder that remembers which files were read whole and found sound |

## Watching and stopping

| Setting | Default | What it does or protects |
|---|---|---|
| `--log-format text\|json`, `BICRAFT_LOG_FORMAT` | `text` | `json` also writes a line for each request ([the log](monitoring.md#the-log)) |
| `--metrics-listen IP:PORT` | none | the figures for Prometheus, **without a sign-in** |
| `--metrics-workspace-label` | off | figures for each workspace, by its name |
| `--ready-memory-percent P` | off | `/readyz` says no above this share of the memory |
| `--shutdown-grace SECS` | 30 | the time running requests have when the server stops |
| `--drain-on-stdin-close` | off | the end of standard input stops the server, for Windows services |
| `--local-offset ±HH:MM\|MIN\|ZONE\|UTC\|machine` | UTC, or the zone `TZ` names | the local time of queries; a zone by its name, `Europe/Paris`, follows summer time |

## Memory and processors

| Variable | Default | What it does |
|---|---|---|
| `BICRAFT_SPILL_DIR` | the temporary folder | where data goes when memory is short: a real disk |
| `BICRAFT_MEMORY_BUDGET` | half of the limit | what a session keeps ready between questions |
| `BICRAFT_QUERY_BUDGET` | from the limit | what one question may take |
| `BICRAFT_SCAN_THREADS` | the processors | how many BIcraft keeps at work: a question, the loading of files, a save |
| `BICRAFT_AGG_THREADS` | a quarter of them | how many prepare sums beside |
| `BICRAFT_AGGREGATIONS` | on | `0`: no sums prepared for the reports |

## Fixed limits

Not settings: 64 workspaces open at once, headers of 16 KB, 10 s to send them and 60 s to send a request's body, 30 s of silence
and 2 hours for an upload.
