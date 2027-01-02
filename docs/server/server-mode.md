# What a session may reach

A server runs commands for other people. This page says what those commands can never touch, whatever a caller asks, and how
much time, memory and disk they may take. Who may call at all is [another page](auth.md).

- [Files: one folder](#files-one-folder)
- [Commands that never run here](#commands-that-never-run-here)
- [The network: closed](#the-network-closed)
- [Limits on time, memory and disk](#limits-on-time-memory-and-disk)
- [What an answer tells](#what-an-answer-tells)
- [Exports](#exports)
- [A read-only server](#a-read-only-server)
- [The language of a reader](#the-language-of-a-reader)
- [A report on a wall screen](#a-report-on-a-wall-screen)
- [What it does not protect from](#what-it-does-not-protect-from)

## Files: one folder

Every path is relative to the workspace's folder and cannot leave it. This holds for each parameter of each command, for
uploads and downloads, and for the paths written inside a project.

- **Refused at once**: an absolute path, a drive letter, `..`, a network share, a device name, a control character. The
  same on every system, so that a workspace means the same everywhere.
- **Links are followed, then checked**: a link that leads out of the folder is refused, one that leads nowhere too. The
  server never makes a link.
- **A zipped project** is refused whole when it holds a link, a protected file, a name that leaves the folder, two names
  that differ by case only, more than 50,000 entries, more than 8 GB unpacked, or a file that swells out of proportion.
- A workspace is a real folder directly under `--root`, named exactly as in the address. Two workspaces never see each
  other's files.
- A query (Power Query) reads files under the workspace only, and only in the folder named for it (`data_root`).

## Commands that never run here

| Command | Why |
|---|---|
| `file.open_in_desktop` | it starts a program on the server |
| `source.credentials`, `source.sign_in`, `source.sign_out` | what one person signs in with would serve everybody in the workspace |
| `source.proxy` | the proxy is the operator's choice (`--proxy`) |
| `view.kept` | what is kept on a computer belongs to its user |
| scripts in Python and R (`allow_connectors: ["python"]`, `["r"]`) | they are programs |

They are not in the list an agent is given, and are refused when called anyway. What a **reader** may run is a
[shorter list](auth.md#what-each-may-do).

## The network: closed

A query that reads a database or the web fails, unless the server was started with `--allow-network`: an editor's **Refresh**
then asks which sources to allow. Even then, no query reaches:

- **the machine the server runs on**, by any of its addresses;
- its local link and its **cloud's metadata service**, which hands out the machine's credentials.

The rule is checked on the address a name leads to, for every kind of source and after each redirect. A database on the same
machine is let through by naming it: `--connect-near 127.0.0.1:5432`.

**Private addresses are not refused**: that is where a company's databases are. An editor's query therefore reaches whatever the
server reaches on your network. Narrow it with a firewall, or a `NetworkPolicy` on Kubernetes.

The accounts of the sources come from the server's environment, for instance `BICRAFT_DATABRICKS_TOKEN`; everyone who may edit
the workspace uses them. Results of Databricks over 25 MB come from another address, its cloud storage: only with
`BICRAFT_DATABRICKS_EXTERNAL_LINKS=1`.

## Limits on time, memory and disk

| Limit | Default | Setting | Past it |
|---|---|---|---|
| memory of the server | two thirds of the machine's, but for 256 MB | `--memory-limit` | the question is refused, the server goes on |
| time of a DAX question | 120 s | `--max-dax-timeout` | a longer `timeout_ms` is refused; a question stops at its time |
| time of a call, or of a whole batch | 600 s | `--max-command-time` | stopped; files stay as they were |
| time of a refresh | 2 h | `--max-refresh-time` | stopped; the former data stays |
| commands in one batch | 500 | `--max-batch` | refused before the first |
| disk of a workspace | none | `--workspace-quota` | uploads, exports and new rows are refused; the open file can still be saved |
| size of an upload | 4 GB | `--max-upload-bytes` | refused before it is read |
| size of a request | 8 MB | `--max-body-bytes` | refused before it is read |
| calls waiting on a workspace | 8 | `--queue` | "busy", try again |
| requests of one person, failed sign-ins | **none** | `--rate-limit`, `--auth-failure-limit` | 429 |

The server always has a memory limit: `none` is refused. A call may run a little past its time, until the piece of work it is
in ends. From 80 % of its quota a workspace is warned in the answers, in the log and in its editors' status bar;
*File › Info* always says how full it is.

## What an answer tells

No answer names a folder of the server: paths are given as the caller knows them. A workspace someone may not open answers
exactly as one that does not exist. An error never quotes a token or a password.

## Exports

A reader exports what they see, and nothing of it is written in the workspace: the file is kept in memory for that page only,
ten minutes at most.

| Export | A reader | A reader held to model roles |
|---|---|---|
| a visual's data, the page as PNG or PDF, print | yes, under their own filters | yes, through their roles |
| the model's documentation | yes | no: it names every object |
| the whole file: converted, or a redacted copy | yes | no: it holds every row |

The report's own setting on data export holds for everybody. A report shown [inside another site](embedding.md) exports nothing
unless its token allows it.

## A read-only server

`--read-only` makes everyone a reader, owners included, and writes nothing under `--root`: no save, no upload, no deletion, no
recovery. Several may serve one folder at once. It cannot go with `--recovery-dir`, `--allow-autosave` or `--viewer-control`. A
file changed by someone else is read again at the next request.

## The language of a reader

Titles, "Total" or "(Blank)" are written in each reader's own language. The first of these that names one decides: the token of an
embedded report, `?lang=fr-FR` in the address, the choice made in the page, the browser's languages, `--lang` of the server,
English. Numbers and dates keep the format of the report. Agents get the language of the session.

## A report on a wall screen

Add `?play=20s` to the address of the app, `/w/shop/view/app/?play=20s`: the pages turn by themselves, 20 seconds each (from 5 s
to 1 h). `&pages=Sales,Stock` picks the pages. It gives no right: a hidden page stays hidden. Press Ctrl+Shift+F for the full
screen, which browsers do not let an address ask for; they keep the screen lit for an `https` address only.

## What it does not protect from

- **Another program that writes in the folder.** A path is checked, then used: whoever can swap a file for a link in between gets
  out. Let the server alone write in `--root`; never share the volume with another program.
- **A hard link** to a file outside looks like any file. Uploads never make one.
- **One caller who takes the whole memory**: the limit is the server's, not each person's.
- **The program itself**: BIcraft puts no wall around its own process. Run it as a user of its own, or in a
  [container](kubernetes.md).

Each parameter that takes a path, and the tests: [the note for developers](../dev/server-mode.md); every threat and its answer:
[the threat model](../dev/security.md).
