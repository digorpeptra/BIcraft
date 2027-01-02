# Recovery and automatic saving: how

What a person sees, the settings and the folders of each system: [recovery](../recovery.md). What this page was before, with the measures: [the history](../history/recovery.md).

The edits made since the last save are kept in a **journal**: one short line a command, and a full copy only when a line cannot replay the edit. Opening the file again offers them back.
Autosave is a timer that runs the ordinary `file.save`, for projects only.

Code: `crates/engine/src/recovery.rs` (journal, replay, commands), `crates/ui/src/recovery.rs` (prompt, File view, status bar, autosave), the hosts in `apps/bicraft-desktop/src/local.rs` and
`crates/mcp/src/http.rs`, `http/viewer.rs`.

## Where journals live

| Host | Folder | Owner |
|---|---|---|
| Desktop app | the [folder of the system](../recovery.md#settings); `BICRAFT_RECOVERY_DIR` overrides it, `$XDG_STATE_HOME` moves it on Linux | the user |
| `bicraft-cli serve` | `--recovery-dir DIR` (or `BICRAFT_RECOVERY_DIR`), one subfolder per workspace; **off** without it | a hash of the identity holding the view; none for the workspace's shared session |
| CLI, `bicraft-cli mcp`, private sessions, tests | none: auto-recovery is off unless the host calls `Session::set_recovery` | — |

A journal is never written next to the user's file, nor in the repository.

**In Kubernetes.** The `bicraft` chart sets `--recovery-dir /var/lib/bicraft/recovery` on a claim
of its own (`<release>-recovery`, 1 GiB, kept on uninstall; `recovery.*` values, on by default),
outside the workspace root so the files API never lists or serves a journal. The controller gives
each workspace a second claim, `bws-<id>-recovery`, mounted at the same place and kept or deleted
with the workspace as its files are (`workspaces.recovery.*`; `status.recoveryClaim`). So an idle
scale to zero, an expired browser view or a pod restart keeps the unsaved edits. Autosave stays
off unless `recovery.allowAutosave` (controller: `workspaces.pod.allowAutosave`).

**Metrics** (`/metrics`, read when scraped): `bicraft_recovery_journals` (journals kept in
`--recovery-dir`) and `bicraft_recovery_journal_bytes` (journals and recovery copies); per
workspace with `--metrics-workspace-label` (`bicraft_workspace_recovery_journals`).

**Privacy.** A journal holds the commands' parameters: DAX, M, names and values. They are never logged or sent anywhere. On a server, the header names the owner by a hash, never by name or id.

## The journal

One file per session and open file: `<path key>-<session id>.jsonl`, JSON lines.

- **Header** (first line): `{"bicraft_recovery": 1, "path", "key", "base", "owner", "created_ms",
  "pid", "started_ms", "view", "data"}`. `base` is the file's identity at open or last save:
  size and modification time; for a PBIP project, the number of its item files and a hash
  (FNV-1a) of their names, sizes and times, `.pbi` folders left out (Desktop rewrites
  `localSettings.json` and the cache on its own). A model never saved has `base.kind`
  `untitled`, an empty `path`, a shared key and `label` (the model's name). `pid` and
  `started_ms` name the instance (the process, and when it first turned auto-recovery on: the
  desktop's launch). `view` is the session's view settings and `data` its data sources when the
  journal starts (below).
- **A command**: `{"seq", "at_ms", "rev", "cmd", "params", "guids"}`, written after the command
  succeeded. `guids` are the GUIDs the command generated (lineage tags, relationship and visual
  names): a replay hands them out again, so it gives the same model and report.
- **An atomic batch** (`batch` with `atomic`): one `{"seq", "at_ms", "rev", "batch": [{"cmd",
  "params"}], "guids"}` line when it commits; nothing when it rolls back.
- **View settings**: `{"seq", "at_ms", "rev", "view": {"ui_language", "culture", "as_of",
  "page"}}`, written when `view.set_language`, `view.set_culture`, `view.set_as_of` or a page
  change (`view.interact`) changes them while the journal exists. They count as no edit, and a
  view setting alone never starts a journal (the file has nothing to recover).
- **Data sources**: `{"seq", "at_ms", "rev", "data": {"data_root", "cache_abf"}}` (with `view`
  too when both changed), written when `file.set_cache_abf` changes them while the journal
  exists. They are where the session reads its tables' data from, never written to the file:
  the folder Power Query `File.Contents` may read (`file.open {data_root}`, `table.import
  {data_root}`) and a PBIP project's explicit cache file (`cache_abf`). The table data an import
  brought in is in the model already (a `#table` literal partition), so the recovery copy keeps
  it; tables whose M query reads a file under `data_root` need the folder back.
- **A recovery copy**: `{"seq", "at_ms", "rev", "copy": "<journal>.copy.json"}`. The copy is the
  session's model, report (resources in hex), read errors and dirty flags in the session's own
  JSON form, written through a temporary file. The journal restarts after it (header, copy line):
  a new file takes its place in one rename, and only then is the copy before it removed, so a
  process stopped at any point leaves a journal that names a copy that is there. (While the copy before it has that name,
  the new one is `<journal>.<seq>.copy.json`, then takes it.)
- **A save about to happen**: `{"saving": [{"path", "size", "sum"} or {"path", "gone"}]}` for a
  project's files, `{"saving": {"size", "mtime_ms"}}` for a single file, written when the new files
  are on the disk and none has replaced an old one. A process stopped after the save and before
  its journal went would else offer edits the file has: a listing that finds those files in place
  drops the journal.

A line that cannot be written (a full disk, or a server's workspace past its `--workspace-quota`) is taken back whole, and the status bar says so; the
next edit writes a recovery copy, since the lines after a missing one would not replay.

Each line is one `write`, so a crash of the process loses nothing written. The file is synced to
disk (`fsync`) with the first line written more than a second after the last sync, every 256
lines, at each recovery copy and when the session goes; a crash of the machine can lose the lines
written since the last sync. A live session holds an exclusive lock on its journal
(`File::try_lock`), so no other session offers or applies it; the lock goes with the process, so
a crash leaves the journal unlocked.

**Released versions** since 0.9.0 read each other's journals and copies: keep it so when a line or a copy's name changes.

**Holder file.** A locked journal cannot be read on Windows, so the session also writes
`<journal>.owner.json` when it opens its journal: `{"bicraft_recovery_owner": 1, "path", "key",
"base", "owner", "label", "pid", "started_ms"}`, our own format. It goes when the session closes
its journal (a save, a clean close, the session dropped); a crash leaves it. A listing counts a
journal as held only while it is locked, so the lock, not the holder file, says whether its
instance is alive: a holder file next to an unlocked journal names an instance that is gone.

### What each command does to the journal

Every row of `COMMANDS` declares `replay` next to `server` and `place`, so a new command has to
decide (`every_command_declares_how_it_is_journaled` checks it: read-only commands are `Skip`,
mutating ones are `Exact`, `Copy` or `Base` unless listed as view settings, and a command reading
a file or the network is never `Exact`).

Where several people edit one session, a line also says who made its edit (`by`, the hash the history
keeps), so that a replayed undo takes back the same step. A replay starts at the last recovery copy: an
undo or redo of a step made before it writes a new copy.

| `replay` | Commands | Journal |
|---|---|---|
| `Exact` | model, report, theme, translation and role edits, `edit.undo`, `edit.redo`  | one line |
| `Copy` | `objects.import`, `table.import`, `table.set_data`, `source.load`, `query.apply`, `query.set_load`, `model.remove_unused`, `model.refresh`, `model.refresh_schema`, `env.apply`, `theme.import`, `identity.import`, `translations.import` (outside inputs: a file, a CSV, a folder, the network); `visual.group_points`, `visual.include`, `visual.exclude`, `visual.add_analysis`, `view.keep_drill` | a recovery copy after it |
| `Skip` | read-only commands; `view.set_language`, `view.set_culture`, `view.set_as_of`, `view.set_direct_query` (never journaled: it opens network connections), `dax.clear_cache`, `dax.aggregations`, `dax.memory`, `view.kept`, `file.set_cache_abf` (view settings and caches, not the file) | nothing (the view settings and the reader's page: a `view` line when a journal exists) |
| `Base` | `file.open`, `file.save`, `file.save_as`, `project.new`, `model.new`, `template.new`, `file.take_changes`, `recovery.apply`, `recovery.discard` | a new base (below) |

- **Undo and redo** are lines too, so a replay runs them in the same order. An undo or redo that
  would move a step made before the journal started (before the last save) cannot replay from the
  file: it writes a recovery copy instead.
- **Images read from a file** (`image.add` and `image.set` with `path`, `page.format` with
  `background_image_path` or `wallpaper_image_path`) write a recovery copy too: the line
  would read the file again. A journal line that names such a file is refused on replay, so a
  tampered journal cannot make the session read a file; with `data` (base64) the line replays.
- **Size cap.** Past 4 MiB (`RecoveryConfig::max_bytes`), a recovery copy replaces the lines.
- **Base changes.** `file.save` deletes the journal (the file holds the edits) and takes the
  saved file as the new base; so does undoing back to the saved state (the session is clean).
  `file.save_as` deletes it too (the edits are in the new file). `file.open`, `model.new` and
  `project.new` over unsaved edits **keep** the old journal (it is offered when that file is
  opened again) and start a new one. When `file.open` reads the *same* file again because another
  program changed it, the old journal gets a recovery copy first: its lines no longer replay.
  `model.refresh` on a PBIX writes the file, so the edits after it have the refreshed file as base.
- **A model never saved** (`model.new`, or a file read into a new model such as a `.vpax`) is
  journaled too, under a key of its own: its first edit writes a recovery copy (there is no file
  to replay lines onto), the next ones are lines. `project.new` and `file.save_as` end that
  journal (the edits are in the new file); `model.new` over it keeps it.
- **Clean close.** `recovery.discard {current: true}` (the window's "Close without saving") and
  `Session::recovery_close` delete the session's journal. Dropping a session, quitting the app
  with unsaved edits, a crash, an expired server view or a server restart leave it.

## Recovery

`file.open` lists the journals of that file left by other sessions (same path key and owner, not
locked) as **offers**: the snapshot's `recovery.offers` and `recovery.list`. Each offer says
`base`: `same` (the file is what it was when the edits started), `changed` or `missing`.

- **Same base**: `recovery.apply` replays the journal through `Session::execute`, each command its
  own undo step, stopping at the first failure; it answers how far it got (`applied`, `total`,
  `failed: {index, command, error}`). A recovery copy, when the journal has one, replaces the
  model and report first (one undo step).
- **Changed base**: the edits are made again on the file as it is now, one by one, up to the first that no longer
  applies (the same `failed`; the journal stays, `kept`, with that edit and those after it). A recovery copy, when the
  journal has one, comes first: it holds what the file was under the edits (`base`), so that they are put beside what changed in
  the file since, object by object. Where both changed the same thing the recovered edit is kept, unsaved, and the answer names it
  (`over`); the other's is still in the file. A copy of 0.16.1 or before has no `base` and replaces the model and report, which the
  offer says (`why`, `merges`).
- **A model never saved** is never offered for the open file: `recovery.list {all: true}` (and the
  desktop's start screen) lists it with `base: "untitled"` and the model's name as `label`, and
  `recovery.apply {id}` recovers it in any session without unsaved edits, an empty one too: the
  session starts a new model, the recovery copy replaces it, the lines after it replay (`base:
  "untitled"` in the answer).
- **View settings** come back after the edits: the journal's last `view` is put back through the
  `view.*` commands (those that differ), and the answer's `view: {applied, errors}` says how
  that went.
- **Data sources** come back too, where the session has none of its own: the journal's last
  `data_root` and `cache_abf` (the latter through `file.set_cache_abf`, with its checks); the
  answer's `data: {restored, kept, errors}` says which (`kept`: the file was opened with another
  one, which stays). A folder or file that is gone (or, on a server, outside the workspace)
  cannot come back: it is not set, the answer's `errors` names it, and the offer says so before
  (`data_missing`, the prompt's note): the tables reading it show no data until a `data_root` is
  given again. A model's stored data (a PBIX's, a project's `.pbi/cache.abf`) is the file's own
  and is read again from the reopened file.
- **Which instance holds a journal.** `recovery.list` also answers `held`: the journals of the
  open file (with `all`, every file's) that a running session holds, from their holder files,
  each with `held: {pid, started_ms, alive: true, this_instance}` (`this_instance`: another tab or
  session of the same process). An offer (an unlocked journal) has `instance: {pid, started_ms,
  alive: false}`, the instance that left it. The desktop's start screen lists held journals after
  the offers ("Open in another running BIcraft (process N, started DATE)", or "Open in another
  tab of this window"), with no Open or Recover.
- **Held as the file opened, free later.** A file opened while another session holds unsaved edits to it (a tab whose command
  runs on, a server that stops while the next one starts, another window) has them offered once that session is gone, without being
  opened again: the desktop window and the server look every second (`Session::recovery_look_again`; on the server for the sessions an
  open page shows, `crates/mcp/src/http/outside.rs`), and `recovery.list` always reads them as they are.
- The open file must have no unsaved edits. Only `Exact` commands replay: a tampered journal
  cannot run a file, network or recovery command. The applied journal is deleted once every edit
  applied. The recovered edits are journaled again in the new session's own journal.
- **A replay that stopped** leaves the journal (`kept` in the answer, its id), and the session remembers how far it came. The
  offer is then what is left: the refused edit and those after it, with `stopped: {command, error}`. `recovery.apply` goes on from
  there, over the edits recovered and unsaved, and `skip: true` leaves the refused edit out. Once the file is saved, the edits it holds
  leave the journal, which then waits for the file as saved, `stopped` in its header, for this session or a later one. Save As writes what is left
  for the new file, and leaves the old file its whole journal. The edits undone, or the session gone before a save, all of it is offered
  again.

### Rebasing onto a new file

On `bicraft-cli serve`, an upload over a file a session holds unsaved edits to (a browser tab's
document view, or the workspace's own session) **merges** instead of being refused
([an upload over an open file](web-deployment.md#an-upload-over-an-open-file)): the uploaded file
becomes the session's base and its edits replay on top, the same way `recovery.apply` replays a
journal (`Session::recovery_pending`, then `Session::recovery_rebase` in a new session that has
opened the new file).

- **Same replay.** Each journaled command runs again through `Session::execute`, its GUIDs handed
  out again, each its own undo step and journaled again in the new session's journal; the view
  settings come back after. The replay **stops at the first command that fails** (a measure the
  upload renamed, a table it removed): the commands before it stay applied, the ones from it on
  are not run, and the session is the new file plus those first edits.
- **Nothing lost silently.** The upload's answer has one `merged` report per session: `{session:
  "view" | "workspace", applied, total, complete, failed: {index, command, error}, not_applied:
  [{command}], kept, revision}`. When the replay stopped, the old session's journal is kept with
  a recovery copy of its edited model and report (`kept`, its id): the merged session offers it
  (`base: "changed"`, recoverable from the copy), so the tab's recovery prompt shows it once the tab's edits are saved, and the
  edited model as it was can be recovered over the upload, or discarded. When every edit
  applied, the old journal is deleted.
- **When it cannot merge**, the upload is refused with 409 as before, nothing written, and the
  message says why: no journal (the server runs without `--recovery-dir`), a journal holding a
  recovery copy (an import, a refresh, an undo past the save or a journal past its cap: the copy
  is a whole model, not edits), a journal write error, or a model never saved. `X-Bicraft-Merge:
  F` on the upload asks for the 409 instead of a merge; a deletion of the file is always refused.
- **The new file cannot be opened** (not a model): the session keeps its edits on the model as it
  was and the report says so (`error`); the file on disk is the upload.

| Command | Does |
|---|---|
| `recovery.list {all?}` | this session's journal (`edits`, `copy`, `error`), the offers for the open file and the journals running sessions hold (`held`, with their instance) (with `all`: every file of the same owner; a server lists its workspace's files only) |
| `recovery.apply {id?, skip?}` | replays an offer (default: the one that stopped here, else the newest recoverable one for the open file); `skip` leaves out the edit it stopped at |
| `recovery.discard {id?, all?, current?}` | removes an offer, the open file's offers, or all of them; `current` drops this session's own journal |

## Saves that are cut short

A save is the old file or the new one, whole, whatever stops it: the process killed, the machine
off, a full disk, a file in use, a folder that became read-only.

A file marked read-only is not replaced, on Linux and macOS as on Windows: the save
is refused before anything is written, a project's as a whole, and the message proposes Save As.

- **One file** (`.pbix`, `.pbit`, `model.bim`, the refreshed data, the exports, the settings):
  `bicraft_env::files` writes `<name>.bicraft-tmp` next to it, syncs it to the disk, then renames
  it over the file. The `.bak` is a second name given to the old file, so it takes no room.
- **A project** is many files: `bicraft_env::changes` stages the new ones and a copy of those they
  replace in `.bicraft-save` beside the `.pbip`, commits the list of changes by one rename, then
  puts the files in place. A failure on the way puts back what was changed. A process stopped
  before the commit has changed nothing; stopped after it, the next opening (by any command that
  reads the project) finishes the save, and `file.open` says so in its `warnings` and the app in its
  notes (`bicraft-cli` on stderr, a merge in its `problems`). When a file was changed by another program in
  between, or the staged files are not all there (a synchronised folder), nothing is touched and the staging
  folder is kept as `.bicraft-save-<time>`; so it is for a failed save still to be taken back. The list is
  data anyone may have written: it reaches only the items' files, the `.pbip` and `.gitignore`, never `.git`,
  never through a link, and takes away only what the save made.
  A new project is built whole in the same folder and moved into place, the `.pbip` last. A merge of
  projects (`file.merge`) is written the same way.
- **Two programs.** Writers of one path on one machine wait for each other (a lock file in the
  temporary folder, `bicraft-locks`): a save holds the project from the moment it lists the files to replace, an
  opening until everything it reads of the project is read. `file.save` and `model.refresh` compare the file with what the
  session read or wrote last (size and time, as the journal's `base`) and refuse to write over a
  file that changed since; `overwrite: true` on `file.save` does it anyway, and `file.take_changes` brings
  the other program's changes in beside the unsaved edits, so that both are saved
  ([several-programs.md](several-programs.md)). A PBIX or a `model.bim`
  that is not there any more is written again, with a warning; a project that is not there is not.
- **Limits.** Another program than BIcraft that reads the project while the files are put in place (some
  milliseconds), or after a crash in that moment and before BIcraft opens it again, sees both saves.
  Items that are links, and a project folder that takes no new file, are written file by file: each
  is whole, not all together, and a failure then says that other files have been saved. A project's
  save needs room for the files it changes and a copy of those it replaces; without that room it is
  refused.

Tests: `crates/env/src/changes.rs` stops and fails a save at each of its steps;
`apps/bicraft-cli/tests/crash.rs` kills `bicraft-cli mcp` and `serve` at random moments
(`BICRAFT_CRASH_ROUNDS`, `BICRAFT_CRASH_SEED`), has two programs save one file, and fills a small disk (`BICRAFT_SMALL_DISK`).

## In the app

- **Prompt.** It opens when the snapshot has an offer and the document no unsaved edits, over which nothing is recovered: with some, once they are saved. An offer that cannot be recovered says why and has Discard and Later only. A reader cannot recover or discard. An offer whose data folder or cache
  file is gone says so before, and a recovery that could not set them back shows the error with the count of edits recovered.
- **File view.** The desktop reads its recovery folder at start, the browser asks its server. A model never saved opens on the desktop in a tab of its own (a new, empty session runs
  `recovery.apply {id}`); in the browser it runs in the open tab, which must have no unsaved edits. Files another running session holds unsaved edits to follow, naming that instance, without a button.
- **Zoom and panes are not journaled.** They are the window's, not the file's: the zoom (`App::view_zoom`) is one setting for every tab, while the page's own View › Page view
  (`page.set_display_option`) is a journaled edit; the panes' state is saved with the window's settings.
- **Closing a tab** with "Close without saving" runs `recovery.discard {current: true}`.

## Autosave

The preference is the window's (`crates/ui/src/prefs.rs`), in the browser too. `file.save` writes only the files that changed (the TMDL and PBIR writers compare before writing) and goes through the same
checks: on a server, a save over a newer file is refused with `file_conflict`, the error shows, and the next attempt waits for the delay again. Every open tab is saved on its own clock, never two saves of
one document at once.

- **Projects only.** Each save of a PBIX or PBIT packs the whole package again; their unsaved edits are still journaled.
- **Servers** allow it only with `--allow-autosave` (the snapshot's `view.limits.autosave`); otherwise the preference says why.

## Cost

A line is one serialization of the parameters and one `write`; a recovery copy is one serialization of the model and the report. An `fsync` every few lines cost far more than the line itself, hence one per
second or 256 lines. `journal_overhead` measures it.
