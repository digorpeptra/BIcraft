# Running the server

How to put `bicraft-cli serve` on the network, give it files, serve many people, watch it and stop it. To see it work
first on your own computer, follow [the five minutes](README.md#start-it-in-five-minutes).

- [On the network](#on-the-network)
- [Files in and out](#files-in-and-out)
- [People working at the same time](#people-working-at-the-same-time)
- [Many readers](#many-readers)
- [Memory, processors and disk](#memory-processors-and-disk)
- [Nothing unsaved is lost, if you ask for it](#nothing-unsaved-is-lost-if-you-ask-for-it)
- [Is it well?](#is-it-well)
- [Stopping and updating](#stopping-and-updating)
- [Several servers for one folder](#several-servers-for-one-folder)
- [Before you let people in](#before-you-let-people-in)
- [Limits](#limits)

## On the network

```sh needs-server
bicraft-cli serve --root /srv/reports --listen 0.0.0.0:7878 \
  --public-url https://bi.example.com:7878 --tls-cert bi.pem --tls-key bi.key \
  --api-tokens /etc/bicraft/tokens.json \
  --reader-grant token:ana=shop --grant token:agent=shop
```

- **`--listen`** says which address of the machine answers. Any other than the computer's own is refused until people
  sign in: at least one [way to sign in](auth.md) and one grant.
- **`--public-url`** is the address people type. The server answers requests that use this name only; name others with
  `--allow-host`. Browsers' clicks are refused when it is wrong.
- **HTTPS** comes from the server itself, as here ([certificates](certificates.md)), or from a proxy in front that
  holds the certificate. Without either, tokens and figures cross the network in clear.
- **A proxy in front** must pass bodies as large as your files, keep a silent answer open for the longest question
  (660 s covers the defaults) and not buffer answers. Every request then comes from its address: see [many
  readers](#many-readers).

The start prints what the server does: its address, how people sign in, its limits, and whether it may reach the
network. Read those lines once.

## Files in and out

Copy a report into its workspace's folder as any file, or send it over HTTP with an editor's token:

```sh needs-server
curl -H "Authorization: Bearer $TOKEN" -T Shop.pbix https://bi.example.com:7878/w/shop/files/Shop.pbix
```

| Request, under `/w/shop/files/` | Does |
|---|---|
| `GET` on a folder | lists it, subfolders included, as JSON |
| `GET` on a file | downloads it |
| `PUT` on a file | uploads it; 412 when it exists, unless the request has the header `Overwrite: T` |
| `POST` on a folder, `Content-Type: application/zip` | unpacks a zipped project there |
| `DELETE` | removes a file; a folder that is not empty needs `Depth: infinity` |

- A reader downloads only, and a reader held to [model roles](auth.md#model-roles) not even that: the file holds every row.
- A file takes its place whole: whoever reads meanwhile sees the old one or the new one. An upload cut short, or past
  `--max-upload-bytes` (4 GB), leaves nothing.
- **When someone has the file open**, readers go to the new one by themselves. An editor without unsaved work too. With
  unsaved work, the edits are put back on top of the new file if the server keeps them
  ([`--recovery-dir`](#nothing-unsaved-is-lost-if-you-ask-for-it)); otherwise the upload is refused (409).

## People working at the same time

- **Editors of a workspace share one session**: each sees the other's change at once, and undoes their own steps
  only. A formula both changed is not replaced silently: the second is asked. Opening another file is refused while
  the other has unsaved work.
- **Readers see saved files only**, never work in progress. The page, slicers and filters of each are their own.
- **A file opened in a tab** (**Open › Browse**) is a session apart: the second of two people to save it is refused, and
  can bring in the other's changes first.
- **An agent** that must not write over someone's change sends `expected_revision` with `run_command` or `batch`: when the
  session has moved since, nothing runs ([MCP server](../agents/mcp.md#two-at-once)).

Readers' questions run side by side; an editor's command waits for those that run, a quarter of a second at most
before they give way.

## Many readers

What each open page costs, and which setting follows:

| | Rule | Setting |
|---|---|---|
| Connections | an open page holds one all the time; pages take half of the connections at most, so allow twice as many as pages open at once | `--max-connections` (128) |
| Behind a proxy | every request has the proxy's address: allow about as many as pages open at once | `--max-connections-per-address` (32) |
| Questions at once | about the number of cores; more only share them | `--max-concurrent-reads` (4) |
| The line behind them | past it, a reader is told to try again in a moment, and the page does | `--max-waiting-reads` (64) |
| Files read at once | one copy in memory for each file, whatever the number of its readers | `--viewer-copies` (1) |

- **An answer is computed once** for all who see the same rows. A role that names its rows (`[Region] = "West"`) costs one
  state for all its people. A **measure** that reads the user's name costs one for each person: put the name in the
  role's filter instead.
- One caller never takes every place, so a long question of an agent does not stop the readers. `--max-dax-timeout`
  (120 s) bounds it.
- **An edit does not wait for a long question.** After a quarter of a second the question gives the report up and begins again beside
  it: a reader's on the saved file, an editor's on a copy with the edits not saved yet, so it answers what they saw. While a report is
  refreshed, its editors go on reading it as it was before. Either takes the memory of a second copy for as long as it lasts; without that
  room, the edit waits.
- **Two people who edit one report** lose nothing of each other's. A dialog that writes back a whole list (the filters of a role, a format by
  rules, a TMDL script) keeps what the other changed since it was opened, or says that both changed the same thing and changes nothing.
- **Reports over a database read live** (DirectQuery) are asked again after the time their author chose, for the whole report or for a page
  left open (*View › Preview › Live refresh*). One page asks for everybody, so ten readers cost the database one reading.
- `BICRAFT_AGG_CACHE`, a folder, keeps the sums a server has made from one start to the next: worth it for one that starts often.

## Memory, processors and disk

- **Memory.** The server always has a limit: `--memory-limit`, else two thirds of what the machine or the container has,
  but for 256 MB. In a container, give the container the limit, half of it and 256 MB. A report of 10 million rows
  takes about 1 GB. While an editor has unsaved work, readers use a copy of the saved file: count the model twice.
- **When the limit is near**, the server puts data on disk and gets slower. A question that does not fit is refused, and
  the server goes on.
- **Disk.** Give the temporary folder (`BICRAFT_SPILL_DIR`) real disk, not memory, and at least the size of your largest
  model unpacked. A save needs the room of the file it replaces: keep `--workspace-quota` below the size of the volume
  by your largest file.
- `--idle-timeout 3600` closes a workspace nobody used for an hour, and opens it again at the next request. One with unsaved
  work stays open, be it only the text of a query tab.

## Nothing unsaved is lost, if you ask for it

By default a server keeps unsaved work in memory only, and **never saves by itself**. `--recovery-dir DIR` writes each
edit there: after a crash, a restart or a tab closed too early, whoever opens the file is offered the edits. Put `DIR` on a
disk that lasts, outside `--root`; it holds people's formulas and names. `--viewer-logins-dir DIR` does the same for who is
signed in and what readers left in their reports ([what is kept](auth.md#what-a-reader-finds-again)).

With either folder, each workspace also opens its last report again after a restart: readers do not wait for an editor to open it.

## Is it well?

| Address | Says | For |
|---|---|---|
| `/healthz` | `ok` while the server answers | restarting it when it does not |
| `/readyz` | `ok`, or 503 with `draining` or `memory` | sending people to it, or not |

Both answer without a token and tell nothing about the reports. With `--ready-memory-percent 90`, `/readyz` says no when
90 % of the memory limit is taken. Logs and figures: [watching the server](monitoring.md).

## Stopping and updating

Ctrl+C, or the signal SIGTERM, stops it properly: new requests are refused (503), those that run have 30 s
(`--shutdown-grace`), then they are cut. **Nothing is saved for anyone**: save first, or use `--recovery-dir`.

| Exit code | Meaning |
|---|---|
| 0 | nothing was lost |
| 2 | it did not start: the message says which setting |
| 3 | requests were cut, or unsaved work was dropped; the last line names the workspaces |
| 130 | a second Ctrl+C ended it at once |

On Windows, closing the console window ends it without waiting. A service manager that cannot send a signal closes the
server's standard input, with `--drain-on-stdin-close`.

To update, stop it, replace the program and start it with the same command: the files need no conversion.

## Several servers for one folder

One server only may write in a folder. To serve more readers, start others with `--read-only` on the same folder, or on a
copy of it: everyone is a reader there, and nothing is written under `--root`. Keep each reader on one server (their page
lives in its memory): most proxies call this a sticky session.

## Before you let people in

- [ ] HTTPS, by the server or by the proxy in front.
- [ ] `tokens.json`, `--recovery-dir` and `--viewer-logins-dir` are outside `--root`, readable by the server's user only.
- [ ] No other program writes in `--root` ([why](server-mode.md#what-it-does-not-protect-from)).
- [ ] `--rate-limit` and `--auth-failure-limit` are set, or the proxy does it: both are off by default.
- [ ] `--allow-network` only if queries must run on the server, and a firewall that lets it out to your sources only.
- [ ] The folder is backed up: the server does not do it.

## Limits

- A server given many reports at once holds 64 open workspaces at most.
- Rate limits and open pages belong to one process: several servers do not share them, and share sign-ins only with the same
  `--viewer-logins-dir`.
- `DateTime.LocalNow` in a query is in UTC on a server, as in the Power BI service, unless `TZ` or
  `--local-offset` gives a time zone, `Europe/Paris` for instance.
- What was measured, on which machine: [the figures](../history/web-deployment.md#many-readers).
