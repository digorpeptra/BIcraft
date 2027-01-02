# Commands and the MCP server

Everything BIcraft does is a **command** of the engine: an id such as `measure.add`, JSON parameters, a JSON answer. The app's buttons, `bicraft-cli run` and agents all run the same ones.
This page says how a command is made, how the MCP server passes calls to them, and the rules that hold over many commands. It gives no list of them:

| You want | Page |
|---|---|
| to use the server from an agent | [the MCP page for agents](../agents/mcp.md), which the archives hold |
| the parameters of one command | [every command](../agents/commands.md), written from the text in the code |
| where its button is | [the buttons](../agents/commands-ui.md) |
| what this page was before, with its measures | [the history](../history/mcp.md) |

A file named here without a folder is in `crates/engine/src/`.

## The server

`bicraft-cli mcp` speaks the Model Context Protocol on its standard input and output: JSON-RPC 2.0, one message a line, no async runtime. It owns one engine `Session`, so the open file stays
open between calls. Logs go to stderr.

| File of `crates/mcp/src/` | Does |
|---|---|
| `lib.rs` | reads a message, answers `initialize`, `ping`, `tools/list` and `tools/call`; the instructions sent to the agent (`INSTRUCTIONS`) |
| `stdio.rs` | the threads around it: one reads, one runs the calls, one writes |
| `tools.rs` | the tools, their schemas, the batch, the checks of a reader and of a revision |
| `http.rs`, `http/` | the same tools over HTTP, for `bicraft-cli serve` ([server](web-deployment.md)) |

| | On stdio | Over HTTP |
|---|---|---|
| Protocol | `SUPPORTED_VERSIONS`: `2025-06-18`, `2025-03-26`, `2024-11-05`; a version it does not know is answered with the first | `2026-07-28` only, without a handshake: each request carries its version |
| Session | one, for the life of the program | one a workspace, and one for each [document view](#document-views) |
| Calls | one after the other, in the order they came | the reads of a session run together, what changes it runs alone (`shared.rs`) |
| Longest message | 64 MiB (`MAX_LINE_BYTES`) | 8 MiB at first (`--max-body-bytes`) |

The server declares the `tools` capability alone: no prompts, no resources. The guides for agents are files, in [`skills/`](../../skills/).

### The tools

Three tools reach every command: `list_commands`, `run_command` and `batch`. The others are one command each under a short name, in the list `CONVENIENCE` of `tools.rs` (`open_file` is
`file.open`, `add_measure` is `measure.add`). They have no code of their own: `call_tool` passes their arguments to the command.

- To add a short name: a row in `CONVENIENCE`, and a schema in `tool_definitions`. Test: `editing_tool_schemas_match_the_engine`. Add few: each one is read by the agent at every start.
- A parameter new in a command is not in the tool's schema by itself. An agent then needs `run_command` for it.
- `list_commands` answers a list short enough to read (`command_listing.rs`): ids and labels without a filter; with one, the parameters of the closest commands until `PARAMS_BUDGET` bytes,
  then their labels, and `next` says how to have the rest. Words that no id or label holds are looked for in the parameters.
- A page drawn (`report.render`) comes back as MCP image blocks, not as text (`take_images`).

### Cancelling, ping and progress

The messages are read while a call runs.

- `notifications/cancelled` raises the flag of the call that runs, or takes one that waits out of the line. It is never answered, as the protocol asks. An unknown id changes nothing; `1` and
  `"1"` are two ids. `ping` is answered at once.
- The flag is `Session::set_cancel`. The work looks at it where it looks at its time (`bicraft_env::deadline`), so a question, a refresh, a save, a page drawn or an export stops and leaves
  the files, the model and the undo steps as they were. A command whose file is already in its place is done, and says so. An atomic batch is rolled back. What a cancellation does not stop:
  [G1103](../history/gaps-done.md#g1103-what-a-cancellation-does-not-stop-2026-12-29-closed-2027-01-01).
- A call with `_meta.progressToken` gets `notifications/progress` each second (`TELL_EVERY`): `progress` is the seconds it has run, `message` what is done now. For a program, the same is in
  `_meta["bicraft/doing"]`: `{what: "loading" | "writing" | "file" | "drawing", table?, rows?, done?, of?, begun?}`, `begun` being how many tables it has begun to load. No `total`: it is not known. A command says what it does with
  `Session::tell_writing`.
- When the input ends, the client has left. What it had sent is still run, but the questions stop one second later (`AFTER_THE_END`), since nobody reads them; what may write is finished, so
  a script that writes its messages and closes loses no file.
- Messages that wait take 64 MiB at most; past that the input is read as the calls end.

Over HTTP, closing the response stream cancels its call. Tests: `stdio_tests.rs`; on files, `crates/engine/tests/files/cancelled_tests.rs`.

### Errors

| Kind | Answer |
|---|---|
| The message is wrong | a JSON-RPC error: `-32700` not JSON, too long or not UTF-8; `-32600` not a request; `-32601` unknown method; `-32602` unknown tool, or arguments that are not an object |
| The command failed | a result with `isError: true`: the message as text, and `{"error": message}` in `structuredContent` |
| A step of a batch failed | the same, with `failed_index`, `failed_command`, `rolled_back` and the `results` before it |
| The session moved on | the same, with a `code`: `revision_conflict`, or `file_conflict` on a server |
| What was checked is wrong | not an error: `validate_dax` answers `valid: false` with its diagnostics |

A failed command leaves the session as it was. Its message is the one the app and the command line give, and says what to do next. Three places write it: `not_found.rs` (a name that does not
exist comes with the closest one, except under a server's model roles, where the closest may be one they hide), `repair_hints.rs` (the command that repairs what a check found, in `next`),
`refusal.rs` (the system's errors in plain words; a fault of BIcraft's own starts with `internal error in`).

A good answer carries its result twice, as `structuredContent` and as the text content, the same compact JSON. The rows of a query are written into that text while they are read, on stdio and over
HTTP, alone and in a batch (`call_tool_text`, `Session::execute_text`, `execute_shared_text`, `batch_text`): no value is built for a cell. Two answers are built first: that of a step whose result a later step refers to, and, over HTTP, one that
names a folder of the server (`paths::named_in`), whose texts are rewritten one by one. Do not add indentation or a third copy. Tests: `query_replies_as_text_are_the_bytes_of_the_value_path`, `a_reply_written_at_once_is_that_of_its_value`.

### Who listens

`Server::with_observer` calls a function after every `tools/call`, failed or not; `Server::with_idle` calls one while no message waits, until it says it is done. The
[live viewer](#live-viewer) uses both. A panic in either is said on stderr and never takes the server down.

### Registering with an agent

`bicraft-cli setup` writes the server's entry in the settings of an agent, and `setup doctor` starts the program, makes the handshake and says who knows it. How to use it:
[the page for agents](../agents/mcp.md#connect). The code is `apps/bicraft-cli/src/setup/`.

| `--client` | Its file | In a project (`--scope project`) |
|---|---|---|
| `claude_code` | `~/.claude.json`, or in `$CLAUDE_CONFIG_DIR` | `.mcp.json` |
| `claude_desktop` | `Claude/claude_desktop_config.json` in the user's application settings; on Windows the Store build's private copy when there is one | none |
| `vscode` | `Code/User/mcp.json` in the user's application settings, under `servers` | `.vscode/mcp.json` |
| `cursor` | `~/.cursor/mcp.json` | `.cursor/mcp.json` |
| `codex` | `config.toml` in `$CODEX_HOME`, or in `~/.codex` | `.codex/config.toml` |

- **Plan, then write.** Every client gets an action before anything is written: `add`, `update`, `unchanged`, `remove`, `none` or `invalid`. One file that does not parse blocks the whole
  run: it is reported, never written over.
- **Only the BIcraft entry changes.** JSON keeps its order, indentation, line ends and mark; Codex's TOML is edited as text, so comments stay. The old file is copied to `<file>.bicraft.bak`,
  the new one put in its place at once, then read back. A file changed since the plan is not written.
- The entry holds the full path of the program that ran, so do not run it from a build folder you will clean.
- `--config-root DIR` (or `BICRAFT_SETUP_HOME`) puts every path under `DIR` and reads no variable of the system. Tests use it (`apps/bicraft-cli/tests/setup.rs`); use it to try a change.

A new client: a variant of `Client` in `clients.rs`, with the public page its file's place comes from.

## A command

### The row in the table

A command is a row of `COMMANDS` in `commands.rs`. Every field is required, so a new command has to decide each:

| Field | Says | Types |
|---|---|---|
| `id`, `label` | its name (`area.verb`), and what it does in a sentence | |
| `params` | its parameters, defaults, refusals and answer. This text is all the documentation there is of them: `list_commands`, `bicraft-cli describe` and [commands.md](../agents/commands.md) are made of it | |
| `run` | a function of the session and the parameters; an error is a `String` | |
| `server` | on a server: allowed, denied with a reason, or using the network; which parameters are paths; whether a reader may run it | `ServerPolicy`, `sandbox.rs` ([server mode](server-mode.md#command-policy)) |
| `replay` | how recovery writes it down: `Exact` (its line is run again), `Copy` (it read something outside: a whole copy), `Skip` (it edits nothing), `Base` (it opens or saves) | `Replay`, `recovery.rs` ([recovery](recovery.md#what-each-command-does-to-the-journal)) |
| `place`, `shortcut`, `enabled`, `form` | its button, key, what the session must hold, and its parameters as a form | `command_ui.rs` ([where a button goes](interface.md#where-a-new-commands-button-goes)) |

`list_commands {detail: true}` gives these fields for a program: `place`, `shortcut`, `needs`, `form`, and with a session `enabled` and `disabled_reason`, worked out from the needs, the
server's policy and the caller's role (`Session::command_enabled`, which changes nothing). `not_undone` says that Undo does not take the command back, and why (`NOT_UNDONE`, `history.rs`).

### Adding one

1. Look for a command that does it already (`cargo xtask map`, `bicraft-cli commands`): a parameter more is better than a twin.
2. Write the function in the module of its subject. Read the parameters through `params.rs`: `allow` refuses a name that is not one of the command's, so that a slip of the pen is told and
   not ignored; a wrong type is an error too. Check everything first and change the session last.
3. Add the row. Say in `params` what an agent needs to call it well, since many will have nothing else: every shape, default, limit and refusal, and the answer.
4. A command that only reads also goes into `READ_ONLY_COMMANDS` (`lib.rs`), or each call counts as a change; and it gets its function on a shared session in `shared.rs`, so that a server
   runs several at once. The compiler proves there that it changes nothing.
5. `cargo xtask commands-ui` writes both pages of commands again; then the button ([interface.md](interface.md#where-a-new-commands-button-goes)).
6. Tests through `Session::execute`, in the folder of its subject under `crates/engine/tests/` ([where a test goes](checks.md#where-engine-tests-go)).

An id or a parameter, once published, is accepted for ever: agents, macros and scripts hold them (`commands_and_parameters_of_an_earlier_version_are_still_accepted`).

| Test over all commands | Guards |
|---|---|
| `every_command_survives_empty_and_hostile_params` (`hostile_params.rs`) | no parameter makes one panic |
| `undo_gives_back_what_was_there_and_redo_the_changed_one` (`commands/undo_tests.rs`) | undo and redo, over random steps |
| `the_commands_undo_leaves_say_so` | what Undo does not take back is in `NOT_UNDONE` |
| `every_command_has_a_deliberate_classification` (`commands/roles_tests.rs`) | what a reader may run |
| `every_path_parameter_is_declared_and_audited` (`sandbox_tests.rs`) | no path escapes a workspace |
| `forms_name_the_parameters_each_command_accepts` (`commands/command_ui_tests.rs`) | the form and the function agree |

### What happens around it

`Session::execute` (`lib.rs`) does the same for every command, in this order: the undo step and the recovery line are prepared; the server's policy refuses it or resolves its paths; the
function runs under `catch_unwind`; then, in the same undo step, value styles and theme colours follow (`value_styles_apply.rs`, `icons.rs`) and visuals over a field parameter are brought up
to date; the step, the line and the macro being recorded are closed. If it may have changed the session, `revision` goes up by one, which is what viewers and `expected_revision` watch.

A command that edits, but was asked only to look (`check: true`, `preview: true`), belongs in the list `probe` of that function: then it leaves no step, no line and no new revision, and what
was kept for the visuals stays. `dry_run: true` changes nothing either, but counts as a revision.

### On a server

- **Readers.** `ServerPolicy` says `Mutating` unless the row says otherwise. A read-only command may have parameters that make it write (`report.render {out}`): name them with
  `read_only_unless`.
- **Several callers.** `expected_revision`, on `run_command` and `batch`, runs only if nothing changed since the caller looked; without it the last writer wins. `read_revision`, in a command's
  `params`, merges what was read before with what others did since ([a list written back](web-deployment.md#a-change-made-on-an-old-state)). Under `serve`, a result's
  `_meta` carries the revision (`io.bicraft/revision`) ([concurrency](web-deployment.md#concurrency-on-one-workspace)).
- **Time and room.** A server caps the steps of a batch, the time of a command and the disk of a workspace (`server_limits.rs`, [caps](server-mode.md#caps)).

## Undo, redo and atomic batches

Every command that changes the model or the report is one undo step (`history.rs`). Reads, failures and commands that changed nothing add none.

- **A step** keeps the model, the report, the diagram and the editor settings as they were before. Parts that did not change are shared between steps, so an edit of the report costs no copy
  of the model. At most 100 steps or about 256 MiB (`HistoryLimits`), the oldest going first.
- **Not taken back**: files. After an undo past a save the session has unsaved edits again; after a redo to the saved state it has none. `file.open` and `model.new` clear the steps.
- **The rows of a PBIX** are in its package, not in the step. A save that drops rows (a table removed, given new data) keeps the former data while a step needs it, so an undo brings them
  back even when no source can be read. An undo after a refresh keeps the new rows.
- **Several editors** of one server session: a step says who made it, and `edit.undo` takes back the caller's own. If someone else edited since, only that step's change is merged out
  (`history_merge.rs`); it is refused, with what stands in the way, when the other changed or uses the same thing. `anyone: true` takes the last step whoever made it. `file.open`,
  `model.new` and `template.new` are refused over someone else's unsaved edits.
- **A text written from an older one**: `measure.set`, `column.set`, `partition.set` and the queries of `query.apply` take `expected_expression`, and refuse if the object has another formula
  by now. The formula bar and the Power Query editor send it.

**A batch** is atomic unless told otherwise (`Session::batch_atomic`). If a step fails, the session goes back to what it was, the open file included if a step opened another. Files written
by a save stay written; the session is then compared with them, so it has unsaved edits where they differ. Once done, it is one undo step; undo and redo cannot run inside. `atomic: false`
keeps the steps before the failure. The command line does the same: `bicraft-cli run --file commands.json`, `--no-atomic`.

### Steps that use earlier results

In a batch, a parameter `{"$ref": "chart.visual"}` stands for a value an earlier step answered (`batch_refs.rs`). It is `STEP.PATH`: the step's place from 0 or its `name`, then keys and list
places (`0.pages.1.name`); `{"$ref": "0"}` is the whole answer. A name is unique, not empty, not a number, and has no dot.

- It is an object, not a text such as `${0.visual}`, because DAX, M and titles may hold any text. No command takes an object whose only key is `$ref`.
- A step that does not exist or comes later is refused before anything runs. A path the answer does not have is known only when the step is reached: that step fails, and the batch is rolled
  back.
- The value is copied as it is, and the server's rules for paths and roles look at the value.

Macros (`macro_record.rs`, `macro_run.rs`) record the commands of a session and play them on another report as one step: [macros](../macros.md). What recovery keeps of commands:
[recovery](recovery.md).

## Editing the model

`edit.rs` works on a copy of the model, which takes the model's place only when all is well.

- **Names** compare without case, as in DAX, in every script (`NameCase` in `crates/model`). A table's is unique in the model, a column's in its table, a measure's in the whole model, and a measure may not have the name of a column of its
  table.
- **DAX is checked against the model as it will be.** A wrong formula refuses the edit, with each fault. `force: true` keeps it, and the faults come back as `warnings`.
- **A `*.set` command changes only what it is given.** `null` or an empty text clears.
- **New objects** get what Power BI Desktop gives them: a `lineageTag`, a GUID for a relationship, its annotations and default formats ([TMDL](../formats/tmdl.md)).

What Desktop refuses or gives of itself is written with each subject: dynamic formats, sort-by columns, keys and date hierarchies in `model_props.rs` and `auto_date.rs`; the rest in
[model objects](../formats/model-objects.md), [parameters](../formats/parameters.md), [groups](../formats/groups.md), [quick measures](../formats/quick-measures.md),
[functions](../formats/dax-udf.md) and [TMDL scripts](../formats/tmdl-view.md).

### Renames and removals

A name is written in many places. An edit that changes or removes one goes through all of them:

| Place | On a rename | On a removal |
|---|---|---|
| DAX of the model, and report-level measures (`dax_rename.rs`) | rewritten: real references only, never a text or a comment (`dax_rewritten`; `update_dax: false` opts out) | refused while a formula uses it; `force` removes it and lists them (`used_by`) |
| What names it outside DAX (`rename_refs.rs`, `remove_refs.rs`): perspectives, translations, the Q&A words, variations, groups, the columns a role hides, calendars | follows, whatever `update_dax` says (`metadata_updated`) | goes with it, and is listed (`perspective_entries_dropped`, `translations_dropped`, `references_dropped`) |
| The report (`refs.rs`) | told in `report`; rewritten with `update_report: true`, the names Desktop derives from the field too, so formatting and bookmarks follow | told in `report`, never touched |
| M queries | never rewritten when a table or column is renamed: Desktop does not either. A shared query's own rename is followed in M | |

`broken` lists the formulas that were right before the edit and are no longer. A new place that names objects belongs in these modules; `renames_tests.rs` looks for the old name everywhere.

### Model reads

`model.summary` gives names. `model.get`, `table.get`, `column.get`, `measure.get` and `relationship.list` give every property in one shape (`model_get.rs`): every key is there, an unset one
is `null` or its TMSL default, and what BIcraft has no key for is under `extra` by its TMSL name, so nothing the file holds is hidden. With `culture`, objects also have their `caption` and
`translation`; `name` stays the DAX name.

When the file holds data, `table.get` and `model.get {detail: "full"}` add `refresh` blocks: the state and time of each partition, as stored
([refresh state](../formats/metadata-sqlitedb.md)). The same is in DAX (`INFO.PARTITIONS()` and its like, [INFO functions](../formats/dax-functions.md)). **Refresh info table**:
`table.add_refresh_info` adds an ordinary import table of one row, the time of the refresh, and a measure over it, so that a page can show it. Nothing adds it by itself.

Translations and their spreadsheet: [translations](../formats/translations.md). Sizes of the stored data (`model.storage_stats`, `model.export_vpax`):
[VertiPaq statistics](../formats/vertipaq-stats.md). A document of the whole model (`model.document`) is `model_doc.rs`: the same model gives the same bytes on every system.

### Where objects are used, and what is unused

`model.usage`, `model.unused` and `model.remove_unused` read one graph (`usage.rs`): a node for each table, column, measure and shared query; an edge where one needs another; and a list of
the uses outside it (the report, relationships, roles, hierarchies, sort-by columns, perspectives, translations). References are resolved by the code that renames.

- **Unused** means that nothing used needs it, through any number of steps. A measure that only an unused measure calls is unused, and `why` says so.
- **When in doubt, it stays.** Keys of relationships, inactive ones too, sort-by targets, roles, hierarchies and calculation groups keep what they name. A formula that does not parse keeps
  every object whose name is in it. `keep_metadata: false` stops perspectives, translations and the Q&A words from keeping objects.
- **A model may serve other reports.** `reports` adds them, and the first warning always says how many were read.
- `model.remove_unused` runs the removals as one edit. It removes nothing if an object named is used after all, or, unless `force`, if what stays would break.

A new thing that can name a field gets its usage here, or an object it uses may be removed. Tests: `crates/engine/tests/report/usage_tests.rs`.

### Column lineage

`model.lineage` (`lineage.rs`) answers "where does this figure come from?" without evaluating: from a visual's field, through DAX and the relationships it crosses, then back through the
steps of the query to the source. The walk in M (`bicraft_data::m::lineage`) follows renames, types, added, split, grouped, expanded and merged columns, and references to other queries. At
anything else it stops with a node `unknown` and its reason: say that you do not know rather than guess. An object is opened once (`repeated`), a loop is marked (`cycle`), and 2,000 nodes
end the answer (`truncated`).

### Importing objects

`objects.import` (`import.rs`; `bicraft-cli import`) copies measures, tables, pages, visuals and more from another file. The source is opened in a private session that is never saved.

1. The selection is closed over what it uses and the target lacks, by name (`dependencies`, each with `required_by`). What the target already has is used, and is no conflict.
2. A name the target has is settled by `on_conflict`: `fail`, `skip`, `replace` or `rename`. A rename is made in the private session by the ordinary commands, so everything imported follows.
3. The result is checked: a formula (`broken`) or a field of a visual (`broken_fields`) that would not hold refuses the import, unless `allow_broken`.

Ids, lineage tags and picture names the target already uses are made anew. A relationship that would give a second active path comes in inactive. Not copied: perspectives, translations,
packages of custom visuals and report-level measures.

## Opening, saving and converting

`save.rs` picks the target; the format crates write. How a file is replaced, and what happens when another program changed it: [memory and files](memory-and-files.md),
[saves cut short](recovery.md#saves-that-are-cut-short), [one file, several programs](several-programs.md). Which edits a PBIX takes: [saving into a package](../formats/pbix-package.md).

- A save writes only what was edited. In a PBIX, every other part keeps its bytes, and an unedited model its compressed data.
- A PBIP report is saved as PBIR; a legacy `report.json` project is converted. **A PBIX keeps the form it has**: an edit that a legacy layout cannot hold refuses the save, naming it.
- A PBIX edit that needs rows BIcraft cannot compute exactly refuses the save, with the reason; the way out is a project (`.pbip`).
- `SecurityBindings` goes when the report changes: Desktop refuses a file whose report no longer matches it, and opens one without.

`file.save_as` to another kind, and `file.convert`, go through the model and the report (`convert.rs`); no format crate calls another:

| To | Model | Report | Rows |
|---|---|---|---|
| `.pbip` | TMDL, or TMSL when asked | PBIR; a legacy report stays legacy unless `report_format: "pbir"` | `.pbi/cache.abf`, unless `cache: false` |
| `.pbit` | TMSL | as the source has it | none |
| `.pbix` | the source's data with the edits written in; else built from nothing (`pbix_new.rs`) | as the source has it | the newest known of each table; else its query runs. A source that cannot run is refused by name, or written empty with `empty_tables` |
| `.bim` | TMSL | none | none |

What a target cannot hold is in `warnings`. The file written is read back before the session moves to it.

**Another project's rows.** `cache_abf` (on `file.open`, `file.set_cache_abf` and the commands that read data) reads a PBIP's rows from a file named, for a copy made without them
(`cache_abf.rs`). It wins over the project's own, is never written, and a missing file is an error, never a silent return to another.

## Data

### Get data

`source.navigate` lists what a file, a database or a service holds, each item with its M query, without changing anything. `source.load` makes tables of some, in one step (`get_data.rs`).
The queries have the form Desktop writes, so that Desktop reads them as its own.

**Three permissions**, never guessed from a query:

- `data_root`: the only folder a query may read files from. There is none at first; it stays the session's once given, and `file.open` forgets it (`datasrc.rs`).
- `allow_connectors`: the kinds of source a call may reach (`CONNECTORS`, `refresh.rs`). A query that needs one not named fails, and says which to name. `python` and `r` run a script of the
  report with the user's rights ([scripts](../formats/scripts.md)); no command suggests them, and a server refuses them.
- the privacy levels, between two sources ([the firewall](../formats/data-sources.md#privacy-levels-and-the-firewall)).

**Credentials** are the session's (`source.credentials`, `source.sign_in`), else the variables of the program. They are never in a file, an answer, a log or the recovery journal, and a
server takes none from a caller. How each kind signs in: [signing in](sign-in.md); its variables: [the page for agents](../agents/mcp.md#credentials).

**Which sources there are**, and what of each query is sent to them: [data sources](../formats/data-sources.md#connectors-bicraft_dataconnect-cratesdatabricks), with a page in
`docs/formats/` for most, which also says whether it was compared with a real server or only with a fake one. A new connector needs a client crate, its row in `CONNECTORS`, a kind in
`source.navigate` and `source.credentials`, its folding, a fake server for its tests, and its line in the page for agents.

Moving sources from test to production without running them (`sources.*`, `env.*`): [sources and profiles](sources-env.md).

### Power Query editor

What **Home › Transform data** does, as commands (`query_*.rs`). BIcraft evaluates M itself; what it knows of the language: [Power Query](../formats/data-sources.md#power-query-m).

- **A draft is a text.** The step commands (`query.apply_step`, `query.edit_step`, `query.remove_step`, `query.move_step`) take a query's M or its name and give the new M. The model does not
  change until `query.apply`, the editor's Close & Apply, which writes the queries and loads their tables again in one step, all or nothing. An agent that changes one query uses
  `partition.set` or `expression.set`.
- **Only the step edited changes**: every other byte of the query, comments and line ends too, stays. Steps are written and named as Power Query does.
- **Drafts see each other**: `queries` gives the editor's drafts of the others, read in place of the model's.
- **Previews read little**: `query.preview` asks the source for the first rows only, and keeps the tables of the steps it read whole
  ([kept steps](../formats/data-sources.md#step-tables-kept-between-previews)).
- **Naming a connector counts as writing** on a server: a reader may not open connections, and the call runs alone.

An agent can test the M it wrote with `query.check`, which compares a query's columns, rows and cells with those expected; a test suite can keep it. `query.column_from_examples`,
`query.step_diff` and the histogram of `query.profile` are BIcraft's own, not Desktop's.

**Without running anything** (`mquery.rs`): `m.validate`, `m.format`, `m.complete`, `m.signature` and `m.hover` read the text alone, for a project whose sources must not be reached.
[Static checks](../formats/data-sources.md#static-checks-without-evaluation-manalyze-m97) say what they find. `PBI_QueryOrder`, Desktop's list of the queries, follows every command.

**A PBIX with data** never keeps a query and the rows of another: Desktop does not. So a save loads again a table whose query changed, and a new query that needs a connector is refused, with
the advice to save a project.

### M error context

An M error says what, not where. `m_error_context.rs` finds the step it starts at: the query is evaluated at each step from the last back, and the earliest of those that end with the same
error is it. The answer is `{step, step_index, expression, span, reason, message, row?, column?, value?, suggestion}`:

- `reason` and `message` are the error's own, never changed: M code matches on them ([interoperability](interoperability.md#power-query-error-messages)).
- `row` (from 0), `column` and `value` are there when the error is in a cell; `value` is what the step read there.
- `suggestion` is `null` or `{kind, text, …}`, in BIcraft's words: `type_change` (a value that is no number or date), `missing_column` and `key_not_found` (with the `closest` name),
  `missing_file`, `damaged_file` (a file its reader refuses: what to do, whatever the part of the format that is wrong).

`query.preview {explain: true}` and `query.check` give it as an object; a refresh, whose error is a text, as lines after the table's message. It takes 15 seconds at most and reads 10,000
rows of a step in a refresh (`MAX_EXPLAIN_MS`, `EXPLAIN_ROWS`); a query that works pays nothing. Tests: `m_error_context_tests.rs`.

### Refreshing data

`model.refresh` runs the queries of the import tables, then computes the calculated tables and columns. It writes nothing unless every table loads, and the error names each that failed. The
whole of it, with the reuse of unchanged queries, the scope and which rows are the newest:
[refresh by BIcraft](../formats/data-sources.md#refresh-by-bicraft-modelrefresh-cratesenginesrcrefreshrs).

| Open | Where the rows go | Code |
|---|---|---|
| a project | `.pbi/bicraft-data.bin`, BIcraft's own file; Desktop's `cache.abf` is never written | `refresh.rs` |
| a PBIX | its `DataModel`, as Desktop's Refresh writes them; the file is written beside, read back, then put in its place | `refresh_pbix.rs` |
| a model in no file | the session's memory, until a save writes them | `fetched.rs` |

- **On a PBIX, some tables**: the ones named, and what reads them. A calculated table is computed again; a table whose calculated columns read them keeps its rows and gets those columns
  anew; the others keep their storage byte for byte. A relationship that no longer holds (a key twice on the one side) refuses the whole.
- **Unsaved edits** of a PBIX refuse a refresh; `force: true` refreshes the saved model and leaves the edits unsaved. Changed load options alone do not refuse it: it applies them.
- **Rows held in memory** have no other copy: they never give way, and what does not fit in the limit is refused, with the way through a file. In a file, `hold: true` does the same for
  tables that have no rows yet (Get data's Load).
- **Tables load side by side**, as many as the model says (`model.set {parallel_loading}`), and the result is in the model's order whatever ends first (`refresh_parallel.rs`).
- **A policy of incremental refresh** is applied once asked for, then at each refresh ([the policy applied](../formats/model-objects.md#the-policy-applied)).

DirectQuery tables are not refreshed: `view.set_direct_query` allows a session to ask their source, and `report.live_refresh` says how old the answers may be, or how often a page asks again ([what is asked](directquery-visuals.md)).

### Queries and rows

`dax.evaluate` answers a DAX query with the [engine](engine.md). It is checked first, and a wrong one is refused with every fault; what the engine lacks is an error that names it, never a
figure that is nearly right. Its limits are constants at the head of `dax_query.rs`; its text says those a caller can set.

Two reads give pages instead of whole answers, and evaluate nothing twice:

- **Data view reads**: `table.rows` (`preview_rows.rs`) looks up the codes of the rows asked. A sort ranks a column's distinct values and orders the rows once; a filter is evaluated once a
  distinct value. The order is kept for the next pages, until the data or the model changes.
- `visual.rows` (`visual_rows.rs`) cuts windows out of a visual's whole result, evaluated once and kept, so totals and visual calculations are over every row
  ([results past a million rows](render.md#results-past-a-million-rows)).

`visual.records` (`see_records.rs`) writes a DAX query for the rows behind a point, under the filters the visual is under, and gives the query. A filter it cannot turn into DAX is named in
`not_applied`: never leave one out in silence. Explaining a point (`visual.analyze`): [explain a figure](analyze-point.md).

### Query detail

`dax.evaluate {detail: true}` and the Performance analyzer (`perf.*`) say where the engine spent its time: BIcraft's measure of itself, never compared with another product's. How it is
traced, and what a change must respect: [engine](engine.md#query-detail). `requests` lists the requests to the column store; one made inside another (`level` above 0) counts in its parent.

| `kind` | Asks the store for |
|---|---|
| `aggregate`, `sums` | one aggregation of a column, by groups; several sums of a table in one pass |
| `terms` | an iterator over a sum of products, as one aggregation a product, listed inside it |
| `iterate` | the rows of an iterator by the values it reads, its expression evaluated once for each |
| `group`, `values`, `rows`, `all` | combinations of columns; distinct values; visible rows; `ALL` of columns |
| `table` | a whole `SUMMARIZECOLUMNS` answered from one kept earlier |

`cache` is `miss`, `hit`, `derived` (from a kept answer with more columns), `aggregation` (a table made from the report's needs) or `none`. `answered: false` marks a request the store gave
up after some work. A reader held to model roles is told no time and no count of work: they would say something of the rows hidden.

### Measures timed

`perf.measures` (`perf.rs`) evaluates each measure alone, at its grand total, and gives the slowest first. `measure_advice.rs` says why and what to write instead; the events of a recording
carry the same `advice`. It rewrites only a form whose other text gives the same figure in every filter context, and its test compares the two. A measure asked for each row of a table has no
single right text: the advice says what to choose.

## Editing the report

`report.rs` and the `visual_*.rs` files check everything against the report and the model first, then change it.

### Fields and roles

A field is a text: `Table[Column]`, `[Measure]`, or `Sum(Table[Column])` with one of nine aggregations. `refs.rs` reads it, resolves it against the model, which fixes its spelling, and finds
the fields inside the PBIR kept as it is.

A **role** is a place of a visual (`Category`, `Y`, `Series`, `Values`). What each type of visual takes was observed from outside ([roles](../formats/visual-roles-bb.md)) and is a table of
`crates/visuals`, which `visual.options` shows. An unknown role, a measure in a role for columns, or one field too many is an error unless `force`; a visual that lacks what it needs to draw
is a warning. A custom visual is held to the roles its package declares ([pbiviz](../formats/pbiviz.md)). A binding is judged for what it adds, so a file already odd can still be edited.

### Declarative reports

`report.apply` makes the report match a description, the *spec*: `report_apply.rs`. Its written form is in [the page for agents](../agents/mcp.md#build-a-whole-report). `report.check` gives
the plan and every fault without changing anything; `report.extract` gives the open report as a spec that applies as no change.

- **Identity.** A `key`, any text of the author, becomes the object's name by a fixed hash (`stable_name`: a page hashes its key, a visual `<page name>/<key>`). The same key is the same
  object in every session and on every system: that is what makes a second run change nothing. Never change this function. A `name` finds an object that exists, or makes one under it.
- **What is left out is left alone**, with one exception: `fields`, when given, is the whole list. Only `prune` removes, and never on a page whose `visuals` are not given.
- **Places.** A visual with all of x, y, width and height is there; with none, or with a `place`, the page's `layout` puts it. An existing one given some of them moves by those only.
- **All or nothing.** The spec is read, resolved and planned on a report nobody touches; one fault, and nothing changes. Faults carry their place, such as
  `spec.pages[0].visuals[2].fields[1]`.
- **Comparing is by meaning**: fields already bound at the same place, a number written another way, or the same props count as no change.

A property added to visuals should be added here too: in `parse_visual`, in the plan, and in `extract_visual`, or a report extracted and applied elsewhere loses it. Tests:
`report_apply_tests.rs`.

### Layout

`page.arrange`, `visual.place` and the spec's `layout` use one function, `place_all` (`layout.rs`): shelves, filled from left to right, or a grid of cells. Its rules and default sizes are at
the head of the file. The places are whole pixels, always the same for the same input; what does not fit is an error that names the visual and the room missing. A group moves with its
members.

### Visual properties

The look of a visual is one object, `props`, that `visual.props` reads, `report.apply` takes, and one command a part changes. Each key's form is in the text of its command; the whole is at
the head of the file:

| Key of `props` | Command | File |
|---|---|---|
| `title`, `sort`, `filters`, `format` | `visual.set_title`, `visual.set_sort`, `visual.filter`, `visual.format` | `visual_props.rs` |
| `series`, `colors` | `visual.series` | `visual_series.rs` |
| `conditional` | `visual.conditional` | `visual_conditional.rs` |
| `axes`, `analytics`, `small_multiples`, `tooltip_page` | `visual.axis`, `visual.analytics`, `visual.small_multiples`, `visual.tooltip_page` | `visual_extras*.rs` |

- **A property not named stays; `null` removes it.** Three keys are whole lists: `sort`, `filters` and `analytics`. A filter left out of `filters` goes, but the card of a bound field stays
  without its condition.
- **Applying what `visual.props` gave changes nothing.** What BIcraft cannot say in its own form comes back as it is (`raw`), and goes back so.
- **Every value written is checked** against the catalogue of formatting ([visual options](../formats/visual-options.md); `visual_catalog.rs`): an unknown object or property is refused with
  the closest one, a value with what is expected. What the visual already has is not checked again. A custom visual's is accepted, with a warning.

A formatting entry in PBIR has a *selector*, and Desktop ignores in silence an entry with the wrong one. Which one BIcraft writes:

| What is formatted | Selector | Note |
|---|---|---|
| the visual | none | |
| a part that has states: new cards, new slicers, buttons, navigators, shapes | `{"id": "default"}`, or the `state` given | `visual_states.rs`; `show` is written without selector as well. `report.validate` warns of the entries Desktop ignores |
| a series, or a column of a table | `{"metadata": queryRef}` | on a bar chart with a single series, the colour goes without selector: Desktop ignores the other there |
| one value of a column (`Product[Name]=Bikes`) | `{"data": [{"scopeId": …}]}` | a chart of several measures ignores it |
| the cells, the totals or both (`apply_to`) | `{"data": [{"dataViewWildcard": …}], "metadata": …}` | conditional formats |

**Value styles** (`value_styles*.rs`) are colours kept on a column of the model and written into every visual that shows it, by hidden measures where a visual needs one:
[value styles](../formats/value-styles.md). The colours an author set are kept, unless `override`. BIcraft's own visuals: [community visuals](community-visuals.md),
[visual identity](../formats/visual-identity.md).

A **heat grid** (`heat_grid.rs`) is a plain matrix with a conditional format, made by one command because an agent that adds each part gets some wrong. It may add columns to the model to put
months in order, and says so in `model_changes`: an agent must tell the person.

### Themes

The look of a report is a base theme, one of Desktop's by name, and over it an optional custom theme, a file of the report. The `theme.*` commands edit the custom one, and make it when there
is none (`theme_edit.rs`). It is checked against Microsoft's published schema; `force` keeps the faults as warnings, and a theme that already had some fails on new ones only. A new report
names its base theme without holding the file, which is Desktop's ([base theme](../formats/pbip.md#base-theme-of-a-new-report-2026-12-13)). In Desktop a built-in visual style wins over a
theme's text class for titles and axis labels: to change those, use `theme.set_visual_style`.

### Pages, pictures and buttons

`rich.rs` inserts text boxes, pictures, icons and buttons, and formats pages; `canvas_edit.rs` moves, aligns, groups, copies and pastes. A picture is decoded before it is kept, typed by its
bytes, at most 16 MB, and kept once however often it is used. A pasted clip is hostile input, checked like a file. Actions and states of buttons: [buttons](../formats/buttons.md); icons:
[icons](../formats/icons.md); the phone's layout: [mobile layout](interface.md#mobile-layout); reading from right to left: [right to left](right-to-left.md).

`view.interact` is what a reader does (a click, a slicer, a drill), and changes neither the model nor the report: [what a reader does](interface.md#what-a-reader-does-on-a-page).

## Checks and their repairs

| Command | Says |
|---|---|
| `dax.validate`, `dax.validate_query`, `m.validate` | whether one text is right |
| `model.validate` | every formula, query and reference; then what is valid but gives wrong totals (`repair_hints.rs`), and what the file holds that its reader does not know. With `values: true` each measure is evaluated too |
| `report.validate` | the PBIR schemas, structure, roles and fields; then what a reader would see wrong (`report_checks.rs`). With `values: true` the visuals are evaluated too |
| `model.analyze` | rules of good practice, and what a rename or a removal left behind |
| `report.contrast` | the colours put on one another, with their contrast ([the check in CI](ci-tests.md#contrast)) |

An answer to a check names the command that repairs what it found, where there is one: `next` for all, `fix` for one finding. Nothing runs a fix by itself.

**Microsoft's rules**, or a file of yours in the same format, are read by `crates/bpa`: [the rule format](../formats/bpa.md), what is evaluated of it, and the findings left out. A rule it
cannot evaluate says `not_evaluated` or `partial`; it never counts as passed.

**BIcraft's own rules** (`report_lint.rs`, `model_lint.rs`) look for what the editing commands refuse to make but a file may hold. An error is severity 3, a warning 2.

| Rule | Severity | Finds | Repair |
|---|---|---|---|
| `REPORT_BROKEN_VISUAL_FIELD` | error | a field or a sort of a visual that the model lacks | `report.rebind` to a near name, else it is taken out |
| `REPORT_BROKEN_FILTER` | error | a filter on such a field | the same |
| `REPORT_BROKEN_DRILLTHROUGH` | error | a drillthrough or tooltip page bound to one | the same |
| `REPORT_BROKEN_FORMATTING` | error | formatting that reads one | the same |
| `REPORT_BROKEN_FIELD_PARAMETER` | error | a field parameter that names one | `parameter.fix_field` |
| `REPORT_BROKEN_BOOKMARK`, `REPORT_BROKEN_PROPERTY` | warning | a bookmark, or any other saved property, that names one | the same: the entry of a list, or the smallest part of a property that is none |
| `REPORT_STALE_QUERYREF` | warning | a field under the `queryRef` of another | `visual.fix_query_refs` |
| `REPORT_STALE_SELECTOR`, `REPORT_DANGLING_INTERACTION` | warning | formatting for a field, or an interaction with a visual, that is not there | `report.remove_reference` |
| `REPORT_LONG_BOOKMARK` | info | a bookmark that also holds the state of other pages than its own | `bookmark.set {own_page_only: true}` |
| `MODEL_DUPLICATE_ACTIVE_RELATIONSHIP`, `MODEL_AMBIGUOUS_FILTER_PATH` | error | two active ways between two tables | one made inactive |
| `MODEL_RELATIONSHIP_KEY_TYPES` | warning | a relationship between two data types | |
| `MODEL_SORT_BY_CYCLE`, `MODEL_SORT_BY_SEVERAL_VALUES` | error | a column sorted by itself in the end, or by one with several values for one of its own | the sort taken off |
| `MODEL_STATIC_AND_DYNAMIC_FORMAT` | error | a measure with both formats | the static one cleared |
| `MODEL_VISIBLE_MEASURE_IN_HIDDEN_TABLE` | warning | a measure hidden with its table, not marked so | |
| `MODEL_RELATIONSHIP_ONE_SIDE_REPEATS` | error | a key twice, or blank, on the one side: a refresh in Power BI fails | |
| `MODEL_RELATIONSHIP_WITHOUT_MATCH`, `MODEL_DAX_VALUE_NOT_IN_DATA` | warning | two keys, or a text, a number or a date in DAX, that the data never match | |
| `MODEL_CALCULATED_DATA_SHOWN_TO_ROLES` | warning | a calculated table or column that shows a role what it hides elsewhere | |
| `M_UNDEFINED_NAME` | error | a query that names a step or a query that does not exist | |
| `REPORT_DUPLICATE_PAGE_NAME`, `REPORT_DUPLICATE_VISUAL_NAME` | error | two pages, or two visuals of a page, with one name | `page.rename`, for a shown name |
| `REPORT_VISUAL_OFF_PAGE`, `REPORT_VISUAL_NO_SIZE` | warning | a visual out of its page, or without a size | `visual.set_position`, for the first |

- **A fix is one command**, one undo step. One that takes references out is offered only if it takes out every one at that place, which is tried on a copy. If readers will see a difference,
  `fix_changes` says which in a sentence (`report_fix.rs`).
- The rules that read data (`model_data.rs`) take 1.5 seconds together and columns of 1,000,000 rows at most; the columns left are named, and the rule is `partial`.
- The report's rules use the walk of `model.usage`, so a place added there is checked here too.
- A new rule: a constant and a row in `RULES`, a finding with `location`, `message` and, if one command repairs it, `fix`. Tests: `report_lint_tests.rs`, `model_lint_tests.rs`.

The [Problems pane](interface.md#problems-pane) runs them after each edit, and [tests in CI](ci-tests.md) from a file.

## Live viewer

`bicraft-cli mcp --view` serves a page that follows the agent's session, and `bicraft-cli view` one that follows a file. How to use them: [for agents](../agents/mcp.md#watch-it-work),
[in a browser](../browser.md). The server, its routes, its limits and what protects it: [the viewer server](interface.md#the-viewer-server). What belongs here, of
`apps/bicraft-cli/src/view_cmd.rs`:

- A snapshot is published after every call, failed ones too, so the page shows the last command and its error. Each evaluates the visuals for a bounded time; while some still wait, the idle
  hook publishes again between calls, so that no call waits for them.
- Clicks on the page are answered between calls too, as `view.interact` on the agent's own session: `view.interactions` tells the agent what the person chose, `{action: "reset"}` forgets it.
- The address is printed on stderr, since stdout is the protocol.

## Document views

On `bicraft-cli serve` a workspace has one session, at `/w/<id>/mcp`. A **document view** is a session of its own on one file, beside it. The browser app opens one for each tab
([document tabs](interface.md#document-tabs-in-the-browser)); any client with credentials may.

| Request | Does |
|---|---|
| `POST /w/<id>/view/api/session` with `{"file": "reports/Sales.pbix"}` (also `data_root`, `cache_abf`), as JSON | opens a view: `{version, view, token, access, file, limits}` |
| `POST /w/<id>/mcp/view/<view>` with `X-Bicraft-Token` | the MCP endpoint, on the view's session |
| `GET …/view/api/state?v=<view>`, `…/api/events?v=`, `…/api/asset/<id>?v=`, `POST …/api/interact?v=` | its snapshot, events, pictures and clicks |
| `POST /w/<id>/view/api/close?v=<view>` with the token | closes it; unsaved edits stay in the recovery journal, if the server keeps one |

- **Whose.** The identity that opened it; another gets 404. An editor's has its own session on the file. A reader's reads the file as saved, and runs reads only (`readview.rs`).
- **Two sessions, one file.** The server counts the revisions of each file (`Views::conflict`). A save by a session that read an older one is refused, nothing written:
  `{"code": "file_conflict", "file", "file_revision", "read_revision"}`. The way on: `file.take_changes` then save, `file.save_as`, or open it again and lose the edits. A refresh of a PBIX
  writes the file, so it is held to the same.
- **An upload over a file a view has unsaved edits to** becomes its base, and the edits are run again on it from the recovery journal ([rebasing](recovery.md#rebasing-onto-a-new-file)).
  Without a journal, or with `X-Bicraft-Merge: F`, it is refused with 409.
- **Limits.** `--max-views-per-user` (8) and `--max-views` a workspace (32). At a cap, the least recently used view with no event stream, no running call and no unsaved edit makes room; else
  429. Too little memory (`--ready-memory-percent`) is 503. A view unused for `--view-idle` seconds (1,800) closes; with unsaved edits, after four times as long.

The code is `crates/mcp/src/http/viewer.rs`; tests: `crates/mcp/tests/http_docviews.rs`.

The channel by which an agent drives and pictures the page a person has open is not a tool of MCP: [the control channel](interface.md#the-control-channel), and
[on a server](web-deployment.md#ui-control-channel).
