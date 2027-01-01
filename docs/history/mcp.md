# MCP server

`bicraft-cli mcp` runs a Model Context Protocol server on stdio (newline-delimited JSON-RPC 2.0,
protocol revisions `2025-06-18`, `2025-03-26` and `2024-11-05`). It drives one in-process engine
session: the file or model an agent opens, with its report, stays open across tool calls until
another one is opened. Logs go to stderr; stdout carries only the protocol. For editors,
`bicraft-cli lsp` gives the same checks over the Language Server Protocol ([lsp.md](../dev/lsp.md)).

```json
{
  "mcpServers": {
    "bicraft": { "command": "bicraft-cli", "args": ["mcp"] }
  }
}
```

### Cancelling, ping and progress

The messages are read while a call runs (2026-12-29); the calls run one at a time, in the order they came.

- `notifications/cancelled {requestId}` stops the call that runs, or takes one that waits out of the line: it is never answered, as the
  protocol asks. A question (`evaluate_dax_query`, a visual's rows, a page), a refresh, a save, a render and an export stop within a second or
  two ([G1103](gaps-done.md#g1103-what-a-cancellation-does-not-stop-2026-12-29-closed-2027-01-01)), and leave the files, the model, its rows and the undo steps as they were. One whose file is in its place already is done.
  A batch stops too, and is rolled back when it is atomic.
  An id that is not known, has ended, or was cancelled already changes nothing; `1` and `"1"` are two ids.
- `ping` is answered at once.
- A call with a `_meta.progressToken` (a text or a whole number) gets `notifications/progress` each second while it runs: `progress` is the
  seconds it has run, `message` says so and what is being done: the table that loads and the rows read of its sources so far (since 2026-12-31), the table that is written, the file being put together, the pages drawn. No `total` is given: it is not known.
  The same for a program, in the notification's `_meta["bicraft/doing"]`: `{what: "loading" | "writing" | "file" | "drawing", table?, rows?, done?, of?}`.
- **The end of the input** means that the client left. What it had sent is still run, but one second later the questions, whose answer nobody
  reads, stop; what may write (an edit, a refresh, a save) is finished, so that a script that writes its messages and closes its end
  loses no file. A script that asks a long question keeps its end open until the answer.
- Messages that wait take 64 MiB at most; past that the input is read as the calls end.

Over HTTP, closing the response stream cancels its call, and a stream whose request has a `progressToken` tells the progress the same way
([web-deployment.md](web-deployment.md)).

Use the full path to the binary if `bicraft-cli` is not on `PATH`
(`target/release/bicraft-cli` after `cargo build --release -p bicraft-cli`). `bicraft-cli setup`
writes this entry for you.

## Setup

`bicraft-cli setup` registers the server with agent clients. It writes the
**absolute path of the running binary** with `args: ["mcp"]`, so run it from the binary you will
keep (for example after `cargo install --path apps/bicraft-cli`), not from a `target/` build.

```sh
bicraft-cli setup --client claude_code --client vscode --dry-run   # show the plan, write nothing
bicraft-cli setup --client claude_code --client vscode --yes   # apply it
bicraft-cli setup --all-detected --yes --json                  # every detected client
bicraft-cli setup uninstall --yes                              # remove the bicraft entries
bicraft-cli setup doctor                                       # handshake + registration check
```

| `--client` | Configuration file (user scope) | Project scope (`--scope project`) | Entry |
|---|---|---|---|
| `claude_code` | `~/.claude.json` (`$CLAUDE_CONFIG_DIR/.claude.json`) | `.mcp.json` | `mcpServers.bicraft` with `type: "stdio"` ([docs](https://code.claude.com/docs/en/mcp)) |
| `claude_desktop` | `%APPDATA%\Claude\claude_desktop_config.json`; `~/Library/Application Support/Claude/…` (macOS); `$XDG_CONFIG_HOME/Claude/…` (Linux) | none | `mcpServers.bicraft` ([docs](https://modelcontextprotocol.io/docs/develop/connect-local-servers)) |
| `vscode` | `Code/User/mcp.json` under `%APPDATA%`, `~/Library/Application Support` or `$XDG_CONFIG_HOME` | `.vscode/mcp.json` | `servers.bicraft` with `type: "stdio"` ([docs](https://code.visualstudio.com/docs/copilot/customization/mcp-servers)) |
| `cursor` | `~/.cursor/mcp.json` | `.cursor/mcp.json` | `mcpServers.bicraft` with `type: "stdio"` ([docs](https://cursor.com/docs/context/mcp)) |
| `codex` | `$CODEX_HOME/config.toml` (default `~/.codex/config.toml`) | `.codex/config.toml` (trusted projects) | `[mcp_servers.bicraft]` `command`, `args` ([docs](https://developers.openai.com/codex/mcp)) |

On Windows, Claude Desktop's MSIX build reads a package-private copy,
`%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude\claude_desktop_config.json`,
once it has saved one; setup uses that file when it exists, the `%APPDATA%` file otherwise. Quit
Claude Desktop fully before applying (a running app can rewrite its configuration). A process
that Claude Desktop started (a terminal in its Code tab) has its `%APPDATA%` writes redirected into
the package; setup detects that view and refuses to write there; run it from an ordinary terminal.

**Selection.** `--client ID` (repeatable) or `--all-detected` (every client whose configuration
file or directory exists). Without them, setup asks in a terminal; otherwise (or with `--yes`) it
only refreshes clients where BIcraft is already registered. Non-interactive `setup uninstall`
(`setup --uninstall` is the same) without `--client` removes every registration it finds.

**What a run does.**

- **Plan first.** Each selected client gets an action: `add`, `update` (another binary path or
  arguments), `unchanged`, `remove`, `none` (nothing to remove) or `invalid`. Setup writes only with
  `--yes` or a `y` at the terminal prompt; `--dry-run` never writes.
- **Malformed files block the run.** Invalid JSON (comments and trailing commas included), a
  top level or `mcpServers`/`servers`/`bicraft` that is not an object, invalid TOML, or a
  Codex entry written with dotted keys or an inline table: the file is reported, never rewritten,
  and nothing is written for any client.
- **Writes are careful.** The old file is copied to `<file>.bicraft.bak` (replacing an older
  backup), the new one is written to a temporary file and renamed over it, then read back and
  checked. A file that changed since the plan is not written. A symbolic link is followed.
- **Only the BIcraft entry changes.** JSON keeps key order, indentation, line endings, BOM and
  final newline; other keys of the entry (`env`…) are kept. Codex's TOML is edited as text: a new
  table is appended, an update replaces only the `command` and `args` values, an uninstall removes
  `[mcp_servers.bicraft]` and its sub-tables; comments and other tables stay byte for byte.
- **Idempotent.** A second run reports `unchanged` and touches nothing.
- Restart the clients listed in `restart` to load the change.

**Doctor.** `bicraft-cli setup doctor` starts `<binary> mcp`, sends `initialize` and `tools/list`,
and reports the server version, protocol and tool count, then each client's `registration`:
`aligned`, `stale` (another command; `registered_command_exists` says if that binary still exists),
`absent` or `invalid`. It is healthy when the handshake works and no client is stale; with
`--client`, those clients must also be `aligned`. Doctor never writes.

**Sandbox.** `--config-root DIR` (or `BICRAFT_SETUP_HOME=DIR`) resolves every path under `DIR`
instead of the home directory (`DIR/.claude.json`, `DIR/AppData/Roaming/…`, `DIR/.config/…`,
`DIR/Library/Application Support/…`) and ignores `APPDATA`, `XDG_CONFIG_HOME`, `CLAUDE_CONFIG_DIR`
and `CODEX_HOME`. `--platform windows|linux|macos` (sandbox only) picks the layout. The tests use
it; it is also a safe way to preview a run.

**JSON output** (`--json`, one document on stdout):

<!-- output of: bicraft-cli setup --client cursor --dry-run --json -->
```json
{
  "status": "planned",
  "operation": "install",
  "scope": "user",
  "dry_run": true,
  "server": {"name": "bicraft", "command": "/home/me/.cargo/bin/bicraft-cli", "args": ["mcp"]},
  "config_root": null,
  "platform": "linux",
  "clients": [
    {"client": "cursor", "name": "Cursor", "path": "/home/me/.cursor/mcp.json", "detected": true,
     "exists": true, "selected": true, "registration": "stale",
     "registered_command": "/old/bicraft", "action": "update", "error": null, "backup": null,
     "result": null}
  ],
  "restart": [],
  "warnings": [],
  "exit_code": 0
}
```

`status` is one of `planned`, `applied`, `unchanged`, `nothing_selected`, `cancelled`,
`needs_confirmation`, `blocked` or `failed`; unselected clients have `action: "skip"`; `result`
is `written` or `failed` after an apply. Doctor's document has `healthy`, `handshake` (`ok`,
`server_name`, `server_version`, `protocol_version`, `tools`, `error`), `clients`, `problems` and
`warnings`.

| Exit code | `setup` | `setup doctor` |
|---|---|---|
| 0 | planned, applied, unchanged, cancelled, nothing selected | healthy |
| 1 | blocked (malformed configuration), needs confirmation (no `--yes`, no terminal) | not healthy |
| 2 | usage error, or a write failed (`failed`) | usage error |

### Agent skills

The repository's [skills/](../../skills/) folder holds task guides for coding agents in the
`SKILL.md` format of the Crafting Apps (frontmatter `name` and `description`, with optional
`references/`). Each guide uses only the commands below.

| Skill | What it guides |
|---|---|
| [bicraft-visual-authoring](../../skills/bicraft-visual-authoring/SKILL.md) | From "make me a visual that…" to a packaged Power BI visual: a built-in BIcraft visual (`visual.add`), a Spec visual (`visual.set_spec`) or a TypeScript one (`visual.scaffold` → `visual.pack` → `visual.import_custom`), then `report.render`, Power BI Desktop and `visual.export_bicraft_visual` |

`bicraft-cli mcp` does not serve skills: the server declares only the `tools` capability, with no
MCP prompts or resources, and `bicraft-cli setup` registers the server without copying skills.
Copy a skill's folder into the agent's skills directory (for Claude Code, `.claude/skills/` in a
project or `~/.claude/skills/`).

## Tools

Every tool runs an engine command, so the MCP server, `bicraft-cli run` and the tests always behave
the same. The convenience tools map 1:1 to the most common commands; `run_command` and `batch`
reach all of them.

| Tool | Command | What it does |
|---|---|---|
| `list_commands` | | `{filter?, detail?}`: the commands whose id or label holds the filter's words (in any order), those named by their id first, with their parameters while the answer stays short, then ids and labels (`next` says how to read the rest); words no id or label holds are looked for in the parameters (`many`, `overlap`); without a filter every id and button label; `detail: true` the whole entries (see *Buttons, shortcuts and forms*). `bicraft-cli commands [FILTER] [--detail]` gives the same answer |
| `run_command` | any | Run one command: `{command, params}` |
| `batch` | any | Run several commands in order; stops at the first error and reports its index and the results so far. `atomic` (default `true`): a failure rolls the whole batch back (see "Undo, redo and atomic batches"). A parameter value `{"$ref": "STEP.PATH"}` takes a value an earlier step answered (see "Steps that use earlier results") |
| `open_file` | `file.open` | Open a `.pbix`/`.pbit`, a `.pbip` file or project folder, or a `model.bim`, or import an Excel workbook's Power Pivot data model (`.xlsx`/`.xlsm`: a new Power BI model held in memory, `imported` in the result, saved with `file.save_as`/`file.convert`, never over the workbook; docs/formats/powerpivot.md); `data_root?` (see *Power Query sources*); `cache_abf?` (PBIP: an explicit data cache, see *Explicit data cache*); or read a `.vpax`, `.pbids`, `.pq`/`.m`, `.pqt`, Dataflow Gen2 or CDM (`model.json`, `*.manifest.cdm.json`) source into a new unsaved model ([formats/import-sources.md](../formats/import-sources.md)) |
| `inspect_file` | `file.inspect` | Kind, parts and formats of the open file, whether its model and report are readable (`model_error`, `report_error`), page and visual counts, `dirty` / `report_dirty` (unsaved edits), and for a thin report its `live_connection` (`type`, `data_source`, `catalog`; its model is published in the Power BI service and not opened, a known limitation: docs/gaps.md G12) |
| `model_summary` | `model.summary` | Tables, columns, measures, relationships and roles; `{expressions: true}` adds the DAX of every measure and calculated column |
| `validate_dax` | `dax.validate` | Parse a DAX expression and bind it against the open model (syntax and arity only without a model); `kind` (measure, calculated_column, calculated_table) adds that object's context rules |
| (`run_command`) | `dax.functions` | The DAX functions with their signatures (`DIVIDE(numerator, denominator[, alternate_result])`) and BIcraft's one-sentence description of each (`description`, `description_fr`: written for BIcraft in its own words), and the keywords; `query` filters by name |
| `validate_model` | `model.validate` | Validate every measure and calculated column; `next` says how to repair names the model lacks; `warnings` lists what is valid but gives wrong totals (an active many-to-many relationship but for a table that only links others, a relationship whose keys mostly find no match in the loaded rows (`unmatched_keys`, with `rows` and `unmatched_rows`), time intelligence over a column of a table that is not a date table), each with its repair in `next`; `references` lists what names nothing or is named twice (`{severity, kind, table?, name, message}`): a relationship, sort-by column, hierarchy level or role on a column or table the model lacks, a hierarchy without levels, two objects of one name (errors), and a perspective, date table or refresh policy that is incomplete (warnings); measures' format strings, KPIs and detail rows are validated like the measures; `format_strings` lists the report's visual fields whose own date format reads a lowercase `m` as minutes (a warning, [formats/locales.md](../formats/locales.md#visuals-a-fields-own-date-format)) |
| `model_usage` | `model.usage` | Where an object is used: DAX (direct and transitive), RLS/OLS, relationships, hierarchies, sort-by, M, field parameters, perspectives, translations, and the report (visual roles, filters, drillthrough, tooltips, bookmarks, formatting, sort); the dependency graph (see "Where objects are used, and what is unused") |
| `model_unused` | `model.unused` | Unused measures, columns, calculated tables and M expressions with the reason, and what only model rules keep; `reports` unions thin reports |
| `remove_unused` | `model.remove_unused` | Remove them (all or `objects`) in one undoable edit; `dry_run` previews |
| (`run_command`) | `model.analyze` | Best-practice rules: Microsoft's BPA rules plus your rule files (see "Best-practice analysis") |
| `new_model` | `model.new` | Start an empty model in memory |
| (`run_command`) | `template.list` | The built-in report templates: `{lang?, thumbnails?}` gives each one's id, name, description, category, pages, other layouts (`variants`), `as_of` and first-page thumbnail (a PNG data URL; `thumbnails: false` leaves it out) ([templates.md](../dev/templates.md)) |
| (`run_command`) | `template.new` | Replace the model and report with a built-in template, in one all-or-nothing step: `{id, lang?, name?, variant?, as_of?}`; a new unsaved document with its synthetic data, measures, theme and report, its dates moved forward by whole months to the last complete month before `as_of` (default the session's date, else today). Returns `{id, lang, variant, model, pages, steps, ran, shifted_months, as_of}` ([templates.md](../dev/templates.md)) |
| `import_table` | `table.import` | Add a table with its rows from a CSV file (or CSV text), an M query or a DAX table expression; `replace: true` gives an existing table new rows |
| `add_date_table` | `model.add_date_table` | Add a marked date table over the model's dates, related to the columns of `relate_to` |
| `new_report` | `report.new` | Start a blank report for a session without one: `{pages?, base_theme?}` |
| `add_table` | `table.add` | Add a table, with an M or DAX (calculated) partition |
| `add_column` | `column.add` | Add a data column or a calculated column |
| `add_measure` | `measure.add` | Add a measure |
| `set_measure` | `measure.set` | Change, rename or reformat a measure |
| `add_relationship` | `relationship.add` | Relate `Table[Column]` (many side) to `Table[Column]` (one side); `name?` (unique) instead of a new GUID. One-to-one cross filters in both directions (its default; `cross_filter: "single"` is refused: Desktop does not open such a file). `security_filtering?`, `assume_referential_integrity?` (DirectQuery or Dual tables); without `active` it is added inactive when another is active between the two tables or paths would become ambiguous; a "one" side with duplicates or blanks, or no unique side (unless many-to-many), is refused; `check: true` answers the review (errors, warnings, suggested cardinality and direction from the data) and changes nothing |
| `set_relationship` | `relationship.set` | Change a relationship in place: `{from, to}` (or `{name}`) as it is now, `new_from?`, `new_to?`, `active?`, `cross_filter?`, cardinalities; a pair that is not related is answered with what `from` is related to |
| `save` | `file.save` | Save the open file: a PBIP project (the report too when it was edited, as PBIR), a PBIX/PBIT (the edited model and/or report, written back in place), or `model.bim`. Every file of a project changes or none; refused when another program changed the file since it was opened (`overwrite: true` writes over it, [recovery.md](../dev/recovery.md#saves-that-are-cut-short)). A PBIX/PBIT with nothing to save is left as it is, its backup too: `unchanged: true` |
| `save_as` | `file.save_as` | Save, or convert, to a new PBIP project (`out/Name.pbip`, with the report), a `.pbit`, a `.pbix` (a project's rows are the newest known, those its last refresh kept or its `.pbi/cache.abf`'s, and `read_at` says when each table's were read; for a table neither holds, a PBIT, a `model.bim` or a new model, the queries are run; `empty_tables: true` writes a table whose source BIcraft cannot run without rows), or `model.bim` (model only); the target becomes the open file. See "Conversions" in *Report rules* |
| `convert` | `file.convert` | Convert a file without opening it (`{from, to, format?, report_format?, cache?, overwrite?, strict?}`); the open file is not touched |
| (`run_command`) | `file.redact` | `{path, out, data?, overwrite?, dry_run?}`: a copy of a PBIX, PBIT, PBIP or model.bim for a bug report that keeps what is known to be harmless. Left out whatever they say (`left_out: [{code, count, what}]`): the text of the queries and parameters (each gives the same columns and types), comments, descriptions, tools' annotations, the settings of the data sources; connection strings, credentials, accounts, paths and URLs found elsewhere (with `data`, the stored text values) become stable placeholders; the stored rows, names, formulas and the report stay, a project copy with its cache rebuilt from the newest rows. `check: {summary, bytes_searched, kept, kept_count, unchecked, unchecked_count}` lists what the finished copy keeps on purpose and what it keeps that nobody checked, each `{code, place, what}`; `summary` is the number of the latter by kind, `{code, count, what}`, what is most likely to tell something first. **`verified` is always `false`**: nothing proves that a copy holds no secret, so show both lists before it is shared. Returns counts, placeholders and their places, never the original values; `dry_run` writes nothing; also `bicraft-cli redact IN OUT [--data]`, `bicraft-cli redact IN --dry-run` ([formats/import-sources.md](../formats/import-sources.md#fileredact)) |
| `diff_files` | `file.diff` | Semantic diff of two files of any format (`{a, b, scope?, ignore_formatting?, ignore_positions?, ignore_whitespace?, format?: "json", "text" or "markdown"}`): model and report objects added, removed, changed, renamed or moved, DAX compared after normalisation; metadata only; read-only ([diff.md](../dev/diff.md)) |
| `import_objects` | `objects.import` | Copy measures, tables, calculated columns, calculation groups, functions, M expressions, roles, pages, visuals, bookmarks or the theme from another file into the open one, with what they use; `on_conflict`: fail, skip, replace or rename; one undoable edit; `dry_run` previews (see "Importing objects from another file") |
| (`run_command`) | `file.textconv` | `{file}`: the canonical text form of one file (sorted objects, one property per line), as `bicraft-cli diff --textconv` gives git ([diff.md](../dev/diff.md)) |
| (`run_command`) | `rdl.outline` | `{path}`: the outline of a paginated report file (`.rdl`): data sources (connection strings with secrets masked), datasets (query text, fields), report parameters (types, defaults, allowed values) and report items with the dataset and fields each uses; read only, nothing rendered ([formats/rdl.md](../formats/rdl.md)); CLI `bicraft-cli rdl PATH` |
| (`run_command`) | `file.merge` | `{base, ours, theirs, path?, out?, report?, on_conflict?}`: a three-way merge by object of three PBIP projects, or of three versions of one of their files (`.tmdl`, `model.bim`, the JSON files), as git's merge driver; objects matched by name then `lineageTag`, a property changed on one side takes that side's, changed on both is a conflict, written between git's markers or as one side's value (`on_conflict`: `markers`, `ours`, `theirs`); a merged project or `model.bim` is read and its references checked: `problems` lists what neither side had; returns `{kind, clean, conflicts: [{file?, path, property, base, ours, theirs}], problems?, changes?, out?, report?, text?}`; read-only without `out` and `report`; also `bicraft-cli merge` and `bicraft-cli merge-driver` ([diff.md](../dev/diff.md#merging-branches)) |
| (`run_command`) | `file.take_changes` | `{}`: when another program changed the open file since the session read or saved it (`file.inspect` says `changed_on_disk`; `file.save` is refused), brings those changes in beside the unsaved edits, by object. Returns `{path, changed, dirty, report_dirty}`; refused, with nothing changed, when both changed the same thing or the file does not read ([several-programs.md](../dev/several-programs.md)) |
| (`run_command`) | `file.open_in_desktop` | Open the saved file (the `.pbix`/`.pbit`, or the project's `.pbip`) with the OS default application, normally Power BI Desktop. `{dry_run?}`; never a path from the caller; returns `{path, opened, unsaved, warning?}` (unsaved edits are not in the file: save first). Read-only. Also the live viewer's button |
| `new_project` | `project.new` | Create `<dir>/<name>.pbip` from the open model and report (or empty ones) and open it |
| `report_summary` | `report.summary` | Pages (name, display name, size, active) and their visuals (type, position, bound fields); visual type counts; distinct fields |
| `add_page` | `page.add` | Add a page: `{display_name, width?, height?, display_option?, index?}` |
| `add_visual` | `visual.add` | Add a visual: `{page, visual_type, x, y, width, height, z?, title?, fields?: [{role, field}], force?}`. Everyday names are understood: a type (`matrix`, `table`, `column chart`), a role by its caption where the type has one it can mean (`Values`, `Axis`, `Legend`), a measure without brackets (`Total Sales`) |
| `bind_field` | `visual.bind` | Bind a field to a data role: `{page, visual, role, field, index?, force?}` |
| `validate_report` | `report.validate` | PBIR schema checks, structure, and every field of visuals and filters against the model; actions, tooltip pages, pictures, themes and custom visuals the report lacks (warnings); `values: true` evaluates the visuals and warns of those that give an error, show nothing although their tables have rows, or repeat one total for each group (without it, only the visuals evaluated already are judged, and `values_not_checked` counts the others: no table is loaded for the check); texts under 8 pt (a warning); `next` names the commands that repair what was found (`report.rebind`, `page.arrange`, `report.contrast`); data labels inside their bars under 4.5:1 of contrast, one warning per series (`series`, `ratio`; charts not evaluated in time count in `labels_not_checked`); a field projected under its queryRef and again under that queryRef plus a digit suffix (`Sum(T.C)` and `Sum(T.C)1`, saved by BIcraft before 2026-10-15; Desktop fails the visual's query) is an error that `report.repair` fixes; a group whose visuals BIcraft 0.9.0 or before saved outside it is a warning that it fixes too |
| `validate_dax_query` | `dax.validate_query` | Parse a DAX query (`DEFINE` MEASURE/VAR/TABLE/COLUMN/FUNCTION, `EVALUATE`, `ORDER BY`, `START AT`) and bind it against the open model without changing it; also `bicraft-cli validate-dax-query` |
| `render_page` | `report.render` | Draw a report page in pure Rust (theme, evaluated data, slicer selections, images, formatting) and return it as an MCP **image** content block (`{type: "image", mimeType: "image/png", data}`; `structuredContent.pages[].image` then says which block); `out` writes PNG files instead. Per-visual `status` (what was drawn): `drawn`, `error` (it says why it can't show its data), `pending` (its data is not read yet), `no_data` (the report has none yet), `preview` (a format or a bound value could not be computed), `placeholder` (a type that is not drawn), `estimate` (a key influencers visual drawn from BIcraft's own estimate, `key_influencers: "estimate"`), `blank` (no field bound), `skipped`; per-visual `data` (what the evaluated dataset holds, language-independent): `ok`, `no_rows`, `blank_values`, `partial_blank`, `not_bound`, `not_evaluated`, with `rows` / `value_cells` / `blank_cells`; `pages[].visuals_without_data`; `fail_on_empty: true` makes visuals without data an error. See [render.md](../dev/render.md#data-states) "Data states" |
| `evaluate_dax_query` | `dax.evaluate` | Run a DAX query over the open file's data and return the rows, like DAX Studio: `{query, max_rows?, timeout_ms?, as_of?, utc_offset_minutes?, allow_cache_abf?, cache_abf?, detail?}` (see *Running DAX queries* and *Query detail*); also `bicraft-cli dax-query` |
| `refresh_model` | `model.refresh` | Refresh the open PBIX file's or PBIP project's import tables with BIcraft, external connectors only when allowed: `{tables?, schema?, allow_connectors?: [name], external_links?, data_root?, force?, backup?, full?, apply_refresh_policy?, effective_date?, partitions?, utc_offset_minutes?}`; a PBIX gets the new rows in its `DataModel` (as Desktop's Refresh writes them), a PBIP project in `.pbi/bicraft-data.bin` (see *Refreshing data with BIcraft*); a PBIP table whose query fails with an M error is named with where the error starts (step, cell, fix; *M error context*); also `bicraft-cli refresh` |
| `run_tests` | `project.test` | Run a project's CI quality gates from its declarative test file (`bicraft.tests.yaml` next to it, or `tests`: a file or the tests inline): DAX assertions over its data by BIcraft's own engine, model rules (validation, BPA, naming, required properties, forbidden functions, expression length), report rules (report.validate by category, visuals per page, alt text, page size, theme, navigation to hidden pages). `{path?, tests?, format?: json|text|junit|sarif, fail_on?: error|warning, base_dir?}`; read-only (`path` opens in a private session). Returns `{passed, exit_code, summary, suites}`, plus `output` (JUnit XML, SARIF 2.1.0, text). See [ci-tests.md](../dev/ci-tests.md); also `bicraft-cli test` |
| `list_sources` | `sources.list` | The data sources of the model's M (files, folders, databases, Databricks, web) with each argument's role, form (literal, parameter, step, computed) and span, plus the parameters and how the sources use them; read-only. See [sources-env.md](../dev/sources-env.md); also `bicraft-cli sources` |
| `rebase_sources` | `sources.rebase` | Move file paths from one root to another (Windows, UNC, POSIX; optionally relative to a text parameter, added when missing) and map servers, databases, Databricks hosts and HTTP paths, URL prefixes. `{from?, to?, param?, servers?, databases?, hosts?, http_paths?, urls?, dry_run?}`; literals only, one edit. On a PBIX that holds rows, tables of files are loaded again from their new place (`reloaded`), all or nothing; other sources are refused there. Also `bicraft-cli sources rebase` |
| `apply_env` | `env.apply` | Apply a profile of `bicraft.env.yaml`: typed parameter values and the profile's mappings, in one edit. `{profile, env_file?, dry_run?}`. Also `bicraft-cli env apply` |
| `check_env` | `env.check` | What a profile does not cover and what it would change; `ok` for CI. `{profile, env_file?}`; read-only. Also `bicraft-cli env check` |

Other editing commands, through `run_command` or `batch`:

| Command | Params |
|---|---|
| `table.import` | `{name, csv? (file path or text), m? (a Power Query query), dax? (a DAX table expression: literals, or `SUMMARIZECOLUMNS`, `ADDCOLUMNS`, `FILTER`… over the model's data), culture? (default the model's where it reads as many columns as the invariant one), encoding? (default found from the bytes), delimiter?, types?: {column: type}, replace?, hidden?, description?, data_root?, allow_connectors?, load?}`: a table with data (CSV is stored as an M `#table` literal partition, `m` is kept as written, `dax` makes a calculated table); `replace` gives an existing table new data. On a PBIX, `file.save` writes the data into the `DataModel`. With `allow_connectors`, `load: true` reads the rows too and holds them in memory (*Rows held in memory* below); without it only the columns are read. See *Power Query sources* below |
| `table.set_data` | `{name, csv?\|m?\|dax?, culture?, encoding?, delimiter?, types?, data_root?}`: new data for an existing table (its relationships are rebuilt on a PBIX save) |
| `table.remove` | `{name, force?}`: also removes the table's relationships and row filters; refused while other DAX uses the table (see *Editing rules*) |
| `table.rename` | `{name, new_name, update_dax?}`: relationships, roles and every DAX reference follow |
| `table.set` | `{name, description?, hidden?, data_category?, key_column?, row_label?}`: `data_category: "Time"` with `key_column` marks a date table (the column gets `isKey`); refused unless the column is a date/time column whose values are unique, not blank, one per day without gaps and at one time of day (checked when the session has the data, `data_checked`); leaving `Time` clears the key. In another table `key_column` moves `isKey` to that column (refused when its values repeat or are blank, checked when the session has the data) and `null` clears it; `row_label` moves `isDefaultLabel` to that column, `null` clears it (the Properties pane's Key column and Row label, [formats/model-objects.md](../formats/model-objects.md#key-column-and-row-label)) |
| `table.set_storage_mode` | `{table, mode: import\|directQuery\|dual, dual_related?}`: writes every partition's `mode`. Refused for a calculated table, a table with a refresh policy, a non-M partition, a query with no connector, and an Import table a PBIX stores; warns about limited relationships (Import with DirectQuery, or two DirectQuery sources) and Dual on the many side; `dual_related` (with `import`) sets the DirectQuery tables on the one side of its relationships to Dual. Returns `previous_mode`, `set_to_dual`, `dual_candidates`, `limited_relationships`. DirectQuery tables are evaluated only once `view.set_direct_query` allows their connector (else visuals: "not evaluated: DirectQuery") |
| `table.set_refresh_policy` | `{table, store: {n, unit}, refresh: {n, unit}, detect_changes?, only_complete_periods?, realtime?}` (units `day\|month\|quarter\|year`): writes the table's `refreshPolicy` (archive and refresh periods, `incrementalPeriodsOffset -1`, `mode: hybrid` for real time, a polling expression on the change detection column, the query as `sourceExpression`). Needs the `RangeStart` and `RangeEnd` Date/Time parameters, an Import table and a filter step on both; the error lists what is missing. Raises the compatibility level to 1550 (1565 for real time). The partitions change when a refresh applies the policy (the service's, or `model.refresh {apply_refresh_policy: true}`) |
| `table.remove_refresh_policy` | `{table}`: removes the table's `refreshPolicy`; partitions that are its ranges become one again, with the query |
| `table.set_aggregations` | `{table, columns: [{column, summarization: groupBy\|sum\|min\|max\|count\|countTableRows\|none, base_table?, base_column?}], precedence?}` (Manage aggregations): writes each listed column's `alternateOf` (`baseColumn` {table, column}, or `baseTable` for Count table rows), removes it with `none`; the columns not listed keep theirs. Refused as Desktop's dialog does (Learn, User-defined aggregations): a detail column of another data type (Group by, Sum, Min, Max), Count or Count table rows on a column that is not a whole number, an Import detail table, chained aggregations, the aggregation table as its own detail table, duplicate entries. Hides the aggregation table, writes `alternateSourcePrecedence`, raises the compatibility level to 1460. One undo step. Visuals are answered from the aggregations that cover them, with an `aggregations` note in their data and the Performance analyzer's detail ([formats/model-objects.md](../formats/model-objects.md#aggregation-hits-2026-12-20)); so is a `dax.evaluate` query when they answer all of it |
| `column.set` | `{table, name, new_name?, data_type?, source_column?, expression?, expected_expression? (the formula the new one was written from; refused when it is another by now; `measure.set` takes it too), format_string?, display_folder?, summarize_by?, hidden?, description?, force?, update_dax?}` |
| `column.rename` | `{table, name, new_name, update_dax?}`: `column.set` with only a new name |
| `column.set` / `column.add` properties | `sort_by_column?: "Column"\|null`, `is_available_in_mdx?`, `is_key?`, `data_category?` (see *Model properties*) |
| `measure.add` / `measure.set` | `format_string_definition?: string\|null`: the dynamic format string; `data_category?: string\|null`: the measure's data category, as a column's (see *Model properties*) |
| `model.set` | `{culture?, discourage_implicit_measures?: bool, source_query_culture?: string\|null, auto_date_time?: bool, relationship_import?: bool, relationship_refresh?: bool, autodetect_relationships?: bool, parallel_loading?: integer, force?}` |
| `model.set_annotation` | `{name, value: string\|null}`; also `table.set_annotation {table, name, value}`, `column.set_annotation {table, column, name, value}`, `measure.set_annotation {measure, table?, name, value}`. `null` removes; returns `previous` |
| `column.remove_variation` | `{table, name, variation?, force?}`: removes a column's date variations (all by default), their relationships and the auto date tables (`LocalDateTable_…`) no other variation uses |
| `column.remove` | `{table, name, force?}`: also removes the relationships that use it; on a calculated table the expression is rewritten to select the other columns (`expression_rewritten`) |
| `measure.rename` | `{name, new_name, table?, update_dax?}`: `measure.set` with only a new name |
| `measure.remove` | `{name, force?}` |
| `measure.move` | `{name, to_table, force?, update_dax?}`: `Table[Measure]` references follow |
| `dax.apply_define` | `{query, measures?: [name], functions?: [name], force?}`: the DAX query view's Update model. Each `DEFINE MEASURE Table[Name] = …` and `DEFINE FUNCTION Name = …` of the query is added, or replaces the expression of the measure or the definition of the function of that name; without either list every definition is applied, with one only the definitions the lists name (functions first, so measures may call them); one undo step, validated with every change made. Returns `{changes: [{table, measure, action: added\|updated\|unchanged} \| {function, action}], added, updated, unchanged, changed}`; an unknown table, a measure of another table or a query that does not parse is an error |
| `dax.format` | `{query, max_width? (20 to 1000, default 100), indent? (0 to 16, default 4), style? (`query`, default, or `formula`)}`: the DAX query view's Format query, for a query (`DEFINE`/`EVALUATE`) or an expression; `style: formula` is the formula bar's Format DAX, BIcraft's style following the DAX formatting conventions SQLBI describes publicly (function names and keywords in upper case, a space before each `(` and inside non-empty brackets, `SUM ( T[C] )`, the expression after `RETURN` on its own line one level in). Except that upper case, only white space changes (tokens, comments, names and texts stay as written, checked); `DEFINE`, `EVALUATE`, `ORDER BY` and `START AT` start a line, each definition one level in, a call or `{…}` that does not fit or holds `VAR` or a line comment gets one argument per line, `VAR` and `RETURN` start lines. Idempotent. Returns `{query, changed}`; text that does not parse is an error |
| `dax.define_query` | `{table?, measure?, references? (default false)}`: the DAX query view's Define all measures and Define with references. `table`: every measure of that table; `measure`: that measure; with `references`, every measure they reference too, transitively (the binder's dependency graph), each before the measures that use it. Returns `{query, measures, evaluated}`: `DEFINE` with one `MEASURE 'Table'[Name] = expression` per measure as the model has it, then `EVALUATE ROW("Name", [Name], …)` of the measures asked for. Read-only |
| `daxq.quick_query` | `{kind, table?, column?, measure?, function?}` (a user-defined function's kinds: [formats/dax-udf.md](../formats/dax-udf.md)): the query a quick query of the DAX query view's Data pane runs, written from the model (G190). `kind`: `top_rows` (`table`: its first 100 rows, `TOPN(100, 'Table')`), `distinct_values` (`table` and `column`: `DISTINCT` ordered by the column), `evaluate_measure` (`measure`: `ROW("Name", [Name])`), `define_measures` (`table`) and `define_with_references` (`measure`), `dax.define_query`'s queries. Returns `{kind, query}`; run it with `dax.evaluate`. Read-only |
| `daxq.column_statistics` | `{table, column}`: the DAX query view's Column statistics (G190): one `EVALUATE ROW` of the column's figures, `Rows`, `Distinct values` and `Blank rows`, `Min` and `Max` for a number or date column, `Average` and `Standard deviation` (population) for a number column (BIcraft's own choice of figures). Returns `{table, column, statistics (the figures' names, in order), query}`; run it with `dax.evaluate`. Read-only |
| `dax.cancel` | `{}`: stops every `dax.evaluate` of the session that started before it (they fail with `cancelled by the client`); read-only, so a server runs it beside the query, and a reader there stops only their own. Returns `{running}`. The desktop app also raises the session's cancel flag as it sends it, so a local query stops before the command's turn |
| `dax.queries` | `{}`: the DAX query view's tabs of the open file, `{tabs: [{name, text}], default_tab, saved_in: project\|session, dirty, generation, error}`; a PBIP project's are read by `file.open` from `<Name>.SemanticModel/DAXQueries/` ([formats/dax-queries.md](../formats/dax-queries.md)) |
| `dax.set_queries` | `{tabs: [{name, text?}], default_tab?}`: replaces the tabs (names are file names: valid on Windows and Linux, unique ignoring case); an unsaved change of its own (`dirty.queries` of the snapshot, no undo step) that `file.save` writes into a PBIP project (one `.dax` file per tab, `.pbi/daxQueries.json`), `file.save_as` and `project.new` into the new project. A PBIX, PBIT or model.bim keeps them for the session (a save warns). The snapshot's `dax_queries` holds the same tabs and a `generation` that changes with every `file.open` |
| `relationship.remove` | `{name}` or `{from, to}` |
| `relationship.set` | `{name}` or `{from, to}`, then `new_name?` (unique, case-insensitive; renames it in place, column variations that name it follow, nothing else names relationships: DAX uses their columns, reports do not refer to them; on a PBIX the row is renamed), `active?`, `cross_filter?: single\|both`, `from_cardinality?`, `to_cardinality?: one\|many`, `security_filtering?: single\|both\|none`: changes the relationship in place (same name); refused for a second active relationship between two tables, a new ambiguous filter path, one-to-many (swap the ends), security filtering both without cross filtering both, a one-to-one with `cross_filter: "single"` (a one-to-one left single-direction, e.g. from an older file, is made both with a note), and a new "one" side with duplicates or blanks (when the data is known). Also `new_from?` / `new_to?` (move an end; a new "one" end is checked against the data), `assume_referential_integrity?`, and `check: true` (the review without a change, as `relationship.add`). On a PBIX, a cardinality or an end change rebuilds its storage under the same name |
| `relationship.autodetect` | `{apply?, only?: [{from, to}]}`: what Manage relationships › Autodetect finds (same column name, ignoring case and ending digits, and data type, not a date/time, in two unrelated tables, a shared value and a unique non-blank side in the data, one per pair of tables, one-to-one first, no ambiguous path; `docs/formats/model-objects.md`). Without `apply`, answers `{candidates, skipped: [{from, to, code, reason}]}` and changes nothing; with `apply: true`, adds them (or those `only` names) in one undo step |
| `diagram.move` | `{table, x, y}` or `{tables: [{table, x, y}]}`, then `diagram?` (a layout tab's name; default the selected one): puts each table's card at that top-left corner of the model diagram, adding its node when the diagram has none (docs/formats/diagram-layout.md); the model becomes dirty and `file.save` writes the layout back (PBIX `DiagramLayout`, PBIP `diagramLayout.json`; a `model.bim` has no place for it, with a warning). One undo step. The Model view's drag of a card runs it, with the cards the file had no place for yet at their current places |
| `diagram.add` | `{name, tables?: [table]}`: a new layout tab after the others (unique name ignoring case, at most 100 layouts), its tables placed in rows of four, made the selected one. One undo step |
| `diagram.rename` | `{name, new_name}`: `selectedDiagram` and `defaultDiagram` follow. One undo step |
| `diagram.remove` | `{name}`: refused for the layout of all tables (ordinal 0, else the first); a selection naming it goes to that layout. One undo step. `table.rename` renames the tables' nodes in every layout |
| `diagram.remove_tables` | `{tables, diagram?}`: takes the tables' cards out of a layout tab (default the selected one), refused for the layout of all tables; the tables stay in the model. One undo step |
| `diagram.set` | `{diagram?, show_database?, related_when_collapsed?, related_on_top?}` (booleans): how the cards of a layout tab (default the selected one) show: the source database in the header, the columns relationships use kept in a collapsed card, those columns first (docs/formats/diagram-layout.md). One undo step |
| `hierarchy.add` | `{table, name, levels: [column \| {name?, column}], hidden?, description?, display_folder?}`: a user hierarchy, top level first; on a PBIX, `file.save` writes its node table |
| `hierarchy.remove` | `{table, name}` |
| `hierarchy.set` | `{table, name, new_name?, levels?: [column \| {name?, column}], rename_levels?: {old: new}, hidden?, description?, display_folder?, update_report?}`: kept levels keep their properties; a rename follows perspectives, translations and date variations, and with `update_report` the visuals, filters and bookmarks that name the hierarchy or its levels |
| `calculation_group.add` | `{name, precedence?, column? (default Name), description?, hidden?}`: a calculation group table (item column, hidden `Ordinal`, `calculationGroup` partition); sets `discourageImplicitMeasures` as Desktop does; precedences must differ |
| `calculation_group.set` | `{name, precedence?, description?, multiple_or_empty_selection_expression?, multiple_or_empty_selection_format_string_expression?, no_selection_expression?, no_selection_format_string_expression?, force?}` (`null` clears; an expression goes with its format string, which is refused without one). `model.set {selection_expression_behavior}` says what a group without the first gives when several items are selected |
| `calculation_group.remove` | `{name, force?}` |
| `calculation_item.add` | `{group, name, expression, ordinal?, format_string_expression?, description?, force?}`: DAX validated (`SELECTEDMEASURE()` and friends); `ordinal` inserts and moves later items down |
| `calculation_item.set` | `{group, name, new_name?, expression?, ordinal? (moves; ordinals become 0..n), format_string_expression?, description?, force?}` |
| `calculation_item.remove` | `{group, name}`. On a PBIX, `file.save` rewrites the group table's rows (one per item) when items are added, removed, renamed or moved |
| `role.add` | `{name, model_permission?}` (default `read`) |
| `role.set_filter` | `{role, table, filter_expression, force?}`: `null` clears the filter |
| `role.remove` | `{name}` |
| `role.rename` | `{name, new_name}`: unique, no comma; View as follows |
| `role.set` | `{name, description?: string \| null, model_permission?}`: at least one; the Properties pane of a role. One undo step |
| `role.check_filter` | `{role?, table, filter_expression}`: the DAX checked as a row filter of `table`, nothing changed; `{valid, empty, errors, warnings, diagnostics}` |
| `role.set_permission` | `{role, table, column?, metadata_permission: "none" \| "read" \| null}`: object-level security of a table or a column (`null` or `"default"` removes it); refused on a table related to two or more other tables; View as treats what every chosen role hides as missing (`docs/formats/model-objects.md`) |
| `perspective.add` | `{name, description?, tables?: [table \| {table, all?, columns?, measures?, hierarchies?}]}`: a perspective with those members (a table name alone: every member), written one by one (`docs/formats/model-objects.md`) |
| `perspective.set` | `{name, new_name?, description?, tables?}`: the `tables` given replace the members (`null` empties it); needs one of the three |
| `perspective.remove` | `{name}` |
| `model.set_properties` | `{objects: [{table} \| {table, column} \| {table, measure} \| {table, hierarchy}], props: {description?, hidden?, synonyms?, display_folder?, format_string?, data_category?, summarize_by?, sort_by_column?, storage_mode?}, force?}`: the same properties on every object through its own setter (a hierarchy's: `hierarchy.set`, which takes description, hidden and display folder), all or nothing, one undo step; a property that does not apply to one of them is refused (`docs/formats/model-objects.md`). The Data pane's Unhide all is one call (G190) |
| `model.replace_dax` | `{find, replace, regex?, match_case?, whole_word?, scope?: {kinds?, tables?, display_folders?, name?}, objects?: [{kind, table, name, measure?}], preview?, force?}`: find and replace in the DAX the model stores. `kinds` default `measure`, `calculated_column`, `calculated_table`; also `calculation_item` (with its format string and a group's selection expressions), `kpi`, `function`, `format_string` (dynamic format strings), `detail_rows`, `row_filter`. The text is searched as text, comments and strings included; with `regex` the `regex` crate's syntax and `$1` / `${name}` in `replace`; `whole_word` skips a match with a letter, digit or underscore next to it; an empty match is skipped. `display_folders` takes a folder and the folders inside it (`Money` covers `Money\Costs`); `name` is part of the object's name; `objects` keeps only those entries of a preview. Every new expression is validated with the DAX binder against the model with every change made. `preview` changes nothing (no undo step, no new revision); apply refuses, naming the objects, when a new expression has an error the old one did not, unless `force`; one that keeps some of its old errors is written and named in `warnings`, so several broken names are replaced one call each. It writes every change as one edit (one undo step). At most 10,000 objects; an expression may not grow past 1 MB. Returns `{preview, objects: [{kind, table, name, measure?, label, matches, before, after, spans_before, spans_after (byte ranges of the matches and of their replacements), valid, diagnostics?}], changed, matches, invalid, warnings?}` |
| `measure.from_template` | `{measures: [name], template?: "ytd" \| "mtd" \| "previous_year" \| "year_over_year_percent", expression?, name?, table?, display_folder?, format_string?, date_column?, on_conflict?: "refuse" \| "skip", preview?, force?}`: one new measure per base measure (1 to 1,000), from one of BIcraft's ready templates or from `expression`, a DAX template where `{measure}` is the base measure's name with `]` doubled (it goes inside brackets: `[{measure}]`), `{table}` its table's name with `'` doubled and `{date}` the date column (`date_column`, else the key column of the one table marked as a date table; refused when there is none or several). Other braces are DAX and stay. `name` is the name pattern (`{measure}` and `{table}` as they are; needed with `expression`, and with several base measures it must hold `{measure}`); a template's own are `{measure} YTD`, `{measure} MTD`, `{measure} PY` and `{measure} YoY %`. `table` is the new measures' table (default each base measure's), `display_folder` and `format_string` absent keep the base measure's (the year-over-year template writes `0.0%`), empty clears. A name already taken (by a measure, a column of the table or another new measure) is refused, nothing created, or with `on_conflict: "skip"` left out and listed. Every expression is validated with the DAX binder; refused unless `force`. One undo step; `preview` changes nothing. Returns `{preview, created: [{table, measure, base, expression, format_string, display_folder, valid, diagnostics?}], skipped: [{measure, base, reason}], invalid, warnings?}` |
| `report.new` | `{pages?: [display names], base_theme?: "fluent2"\|"none"}` (tool `new_report`): a blank report for a session without one (after `new_model`), of one page or of the pages named; `none` names no base theme ([templates.md](../dev/templates.md#the-look)) |
| `report.apply` | `{spec, prune?: true \| "visuals" \| "all", dry_run?, force?}`: makes the report match a declarative spec; re-applying is a no-op (see *Declarative reports*); a `type` may name one of BIcraft's visuals, embedded on first use (`installed`) |
| `report.check` | `{spec, prune?, force?}`: read-only; the changes `report.apply` would make, and every error |
| `report.repair` | `{page?, visual? (needs page)}`: repairs what `report.validate` reports as fixable. Today: a visual whose query projects one field under two queryRefs (e.g. a scatter chart's Y and Size as `Sum(Sales.Qty)` and `Sum(Sales.Qty)1`) gets the first queryRef (and `nativeQueryRef`) on every projection of the field, and `metadata` selectors naming the duplicate follow; a legacy layout then selects the field once on save. Only a digit suffix of the first queryRef counts: Desktop itself gives one field other distinct queryRefs in some visuals (`T.M` and `T.M (…)`), which stay; projections of different fields are never touched, whatever their names. Re-binding the visual (`visual.bind`, `report.apply` `fields`) repairs it too. It also puts back the visuals of a group BIcraft 0.9.0 or before saved with their positions on the page ([pbir.md](../formats/pbir.md), "Visual groups"): only a group whose members all fit in it that way and leave it as they are. And it gives another internal name to the second of two pages, or visuals of a page, that macOS or Windows takes for one folder (`STRASSE`, `straße`), which no save writes; what names it follows. Returns `{count, fixed: [{page, visual, kind: "duplicate_query_ref", kept, replaced} \| {page, visual (the group), kind: "shifted_group", moved} \| {page, visual?, kind: "one_folder", renamed: {from, to}}]}` |
| `report.rebind` | `{from: "Table[Name]", to: field}`, or two hierarchy levels as `Table[Hierarchy].[Level]`: `from` is a column, measure or level the model lacks (refused when it resolves, unless `replace: true` shows `to` in its place everywhere in the report; `[Measure]` alone when the report gives it one table); every reference of `to`'s kind to it (visual roles and sorts, filters, drillthrough and tooltip bindings, formatting, bookmarks, other properties) is pointed at `to`, with the stored queryRefs, selectors, bookmark states and phone layout that name it, as `column.rename` with `update_report` rewrites the report. Refused, changing nothing, when nothing refers to `from`, or when the table changes for a reference written through a query alias (`From`). One undo step. Returns `{from, to, kind, affected_bindings, affected_binding_count, other_references, other_reference_count, query_refs_updated?}` |
| `report.remove_reference` | `{place, field?, page?, visual?, bookmark?, query_ref?}`: removes what names `field` (a column, a measure or `Table[Hierarchy].[Level]`; it may be missing from the model) at one place. `place: "drillthrough"` with `page`: the page's drillthrough (or tooltip) filter cards on the field and the `pageBinding` parameters bound to them or naming it; `"formatting"` with `page` and `visual`, `page`, or neither (the report): each formatted property naming the field in `objects` / `visualContainerObjects` (an entry whose selector names it goes whole; an entry, object or formatting key left empty goes); `"bookmark"` with `bookmark`: each entry of the bookmark's lists (filters, sorts, formatting) naming it; `"sort"` with `page` and `visual`: the visual's sorts on it; `"filter"` with `page` and `visual`, `page`, or neither: the filter cards naming it; `"property"`, same places: the entries of any other saved list naming it (a matrix's `expansionStates`). Two places take no `field`: `"selector"` with `page`, `visual` and `query_ref`: the formatting keyed to a queryRef no field of the visual has; `"interaction"` with `page` and `visual`: the interactions with a visual that is not on the page. Refused, changing nothing, when nothing there matches, what it names still applies, or a reference would remain. Returns `{field \| query_ref \| visual, place, at, removed}` |
| `visual.fix_query_refs` | `{page, visual}`: each projection whose `queryRef` names another field (`REPORT_STALE_QUERYREF`) takes the field's own (`Sales.Total`, `Sum(Sales.Amount)`), unless another projection of the visual already has it; selectors, expansion states, the visual's state in bookmarks and its phone layout follow. Refused when there is none to rename. Returns `{renamed: [{role, field, from, to}], kept, references_updated}` |
| `report.extract` | `{page?}`: read-only; the report as a spec that `report.apply` accepts with no change |
| `report.render` | `{page?, out?, scale?, format?: "png", font_dirs?, system_fonts?, badges?, ui_language?, culture?, format_culture?, as_of?, text_dump?, lcd_text?, high_contrast?, fail_on_empty?, key_influencers?, scroll?}`: read-only; pages to PNG without Power BI Desktop (every page without `page`; `out` a `.png` for one page, a folder or `name.png` → `name-<n>.png` for several; without `out` the PNGs come back as base64, which the MCP tools turn into image blocks). Fonts: the system's (Segoe UI…), `font_dirs`, `BICRAFT_FONT_DIRS`, then the bundled Selawik. `ui_language` (e.g. `fr-FR`) sets the language of the generated text for this call only (see `view.set_language`); `format_culture` the culture of numbers and dates (default the model's); `culture` only the model translation whose captions name fields (a culture without translations, or the model's own, draws the stored names and adds `warnings`; only a malformed name is refused); `as_of` the date `TODAY()`/`NOW()` return. `text_dump: true` also lists every drawn text run (string, font, px size, weight, colour, box in report pixels, `clipped: true` when the edge of the box it is drawn in cuts it; with `out`, a `.json` beside each PNG) for the render oracle's text check. `lcd_text: true` draws upright text with subpixel (ClearType-like) antialiasing, as the app draws its pages on screens under 175 % (default grayscale; [render.md](../dev/render.md#subpixel-text) "Subpixel text"). `high_contrast: true` draws the pages with the app's high-contrast palette (View › High-contrast colours: black page, white text, bright series colours; [render.md](../dev/render.md#high-contrast) "High contrast"); the file does not change. Result: `pages[]` with `visuals[]` = `{name, type, status, note, data, rows?, value_cells?, blank_cells?}` (`status` = what was drawn; `data` = what the evaluated dataset holds: `ok`, `no_rows`, `blank_values`, `partial_blank`, `not_bound`, `not_evaluated`; counts only with a dataset) and `visuals_without_data` (visuals whose `data` is `no_rows`, `blank_values` or `not_evaluated`); before them, `visuals_not_shown` (how many visuals say why they show no value) and `visuals_filters_ignored` (how many show their figures without a filter that could not be read), when there are some, `warnings` naming them; `fail_on_empty: true` returns an error naming them instead (see [render.md](../dev/render.md#data-states) "Data states"). `key_influencers: "estimate"` draws key influencers visuals from BIcraft's own estimate, badged, instead of the placeholder ([key-influencers.md](../dev/key-influencers.md)). Each visual is drawn as on screen: from `scroll` (`{visual name: first item shown}`, the app's positions; default the first item), its rows past the snapshot's read as `visual.rows` reads them, so a chart over a continuous axis draws its whole range reduced ([render.md](../dev/render.md#exports-drawn-as-on-screen)). Also `bicraft-cli render FILE [--page P] [--out F] [--lang TAG] [--culture NAME] [--format-culture NAME] [--as-of DATE] [--text-json] [--lcd-text] [--high-contrast] [--fail-on-empty] [--key-influencers estimate]` (exit 1 when a visual has no data, after writing). See [render.md](../dev/render.md) |
| `report.export_pdf` | `{out?, pages?: "all"\|"current"\|"2-4"\|name\|index\|[…], hidden?, title?, scale?, font_dirs?, system_fonts?, ui_language?, format_culture?, as_of?, pdf_ua?, pdf_a?, data_tables?, high_contrast?, scroll?}`: report pages to one PDF file, as Desktop's Export to PDF: one PDF page per report page at its size (0.75 pt per report pixel), drawn as `report.render` draws it, shapes as vector paths, text as real text with embedded font subsets and a ToUnicode map (selectable, searchable), a bookmark per page and a tagged structure (a section per page and visual in reading order, paragraphs, a figure with the visual's alt text or a chart's title, table visuals as tables of header and data cells); `pdf_ua` (default true) identifies the file as PDF/UA-1 in its XMP metadata, `pdf_a` (default false) as PDF/A-2b with an sRGB output intent; `data_tables` (default true) gives a chart's first 100 rows as a table for screen readers, nothing drawn, never when the report does not allow exporting data; a CFF face (`.otf`) is embedded whole; a face whose licence (`fsType`) forbids embedding is drawn as outlines with invisible searchable text. Every page not hidden by default; `hidden: true` adds hidden ones to `"all"` and ranges; pages named one by one are exported even when hidden. `out` is a workspace path in server mode; without it nothing is written and the answer carries the file (`name`, `media_type`, `data` in base64, at most 64 MB). Result: `{path, bytes, title, pages: [{index, page, display_name, width_pt, height_pt, visuals, raster_parts}], fonts: [{name, embedded, glyphs}], conformance: {pdf_ua, pdf_a: "2b"\|null}, skipped_hidden, warnings?}`, after `visuals_not_shown?` and `visuals_filters_ignored?` as `report.render`. Writes a file only: no revision, no undo step. Also `bicraft-cli export-pdf FILE [--out F.pdf] [--pages P] [--hidden]`, and the viewer page's Export to PDF ([interface.md](../dev/interface.md#exports-from-the-viewer) "Exports"). A matrix is tagged as a table with spanning column headers and row headers per level. See [render.md](../dev/render.md#pdf-and-printing) "PDF" `high_contrast: true` draws the pages with the high-contrast palette, as `report.render {high_contrast}` (black page, white text, bright series colours; the file does not change; `bicraft-cli export-pdf --high-contrast`). |
| `report.print` | `{pages?, hidden?, title?, out?, dry_run?, ui_language?, scroll?}`: the pages as `report.export_pdf` writes them, to `out` (default `<title>.pdf` in this user's own print folder, in the temporary folder; required in server mode), then handed to the OS's default application for `.pdf` files to print (`explorer.exe`, `open` or `xdg-open`, no shell); nothing is opened in server mode or with `dry_run: true`. Result: `report.export_pdf`'s and `{opened}`. See [render.md](../dev/render.md#pdf-and-printing) "Print" |
| `visual.export_data` | `{visual, page?, out?, format?: "csv"\|"xlsx", kind?: "summarized"\|"underlying"\|"current_layout", format_culture?}`: a visual's data to a file (without `out`, in the answer, as `report.export_pdf`), as its More options › Export data. Summarized (default): the visual's fields in their order, aggregated as the visual aggregates them, of a hierarchy the levels the visual shows, under its filters, slicers and cross-filters. Underlying: aggregated columns grouped instead, then flattened as Microsoft Learn describes the underlying export (BIcraft's reading): the other visible columns of each table that holds an aggregated column or a measure of the visual, and the visible measures of each table that holds one of its measures, a row per distinct combination, measures on each row; only when the report allows it. Current layout (XLSX only): the summarized data in the visual's shape, a matrix with column fields as a cross table (a header row per column field, each label merged over its values, then the row fields' and values' names, a row per row key), other visuals as the summarized table; at most 150,000 cells of values, no subtotals. At most 30,000 rows to CSV and 150,000 to XLSX (Power BI's limits; past them the first rows, `truncated: true` and a warning). A visual of columns only (no measure or aggregation, no measure filter, visual calculation or "Show value as") is read for its first rows in its order while the rows stream by, without grouping the others, at any table size; `total_rows` is then null past 2,000,000 distinct rows, which are not counted further. With measures too, the first rows are found without computing the others where the order allows it, at any table size; the others are counted, and `total_rows` is null where that takes too much work. The export stops at its time budget (120 s) and writes the rows made, `truncated: true` and a warning. CSV, as Power BI Desktop 2.160 writes it ([formats/export-data.md](../formats/export-data.md)): UTF-8 with a BOM, CRLF, RFC 4180 quoting, a `'` before text starting with `=`, `+`, `-`, `@`, `true`/`false`, dates and date-times as `yyyy-mm-dd hh:mm:ss` whatever their format string, a number with a format string formatted by it without group separators in `format_culture` (default the model's culture; Desktop uses its display culture), one without as its exact text with a `.`. XLSX: one sheet `Data`, numbers as numbers and dates as dates, shown by their format strings (as text where a cell would change them: [formats/export-data.md](../formats/export-data.md#xlsx-read-by-other-programs-2026-12-24)), and a first row `Applied filters: …` naming the filters, slicers and selection that apply to the visual, in BIcraft's words (none when nothing applies; CSV files have no such row). Refused when the report's `exportDataMode` forbids it. Result: `{path, bytes, format, kind, page, visual, columns, rows, total_rows, limit, truncated, export_data_mode, applied_filters, warnings?}`. The viewer page of `bicraft-cli view` runs it from a visual's More options (⋯) ([interface.md](../dev/interface.md#exports-from-the-viewer) "Exports") |
| `report.custom_visuals` | `{}`: read-only; embedded custom visuals (`CustomVisuals/<guid>/` files with their `report.json` package: name, version, API version, data roles, files, issues), with `roles` (`{name, kind, max, drill, display_name, description?}`, named in the window's language) and `role_conditions` as the package's capabilities declare them, AppSource (`publicCustomVisuals`) and organization visuals, each with the visuals that use it; `bicraft`: BIcraft's own visuals (name, guid, version, `embedded`, `embedded_version`, `current`, roles, `used_by`), which `visual.add` and `visual.set_type` take by name and embed on first use, and whose unused packages a save drops (docs/dev/community-visuals.md "Built in by default") |
| `visual.import_custom` | `{path \| data}`: imports a `.pbiviz` (at most 32 MB, read as hostile input: capped sizes and entries, ZIP-bomb guard, plain names only) into `CustomVisuals/<guid>/` with its `CustomVisual` resource package; the same guid replaces it; PBIR reports only. Its JavaScript is never run: the visual is drawn as a placeholder with its icon and name (docs/formats/pbiviz.md) |
| `visual.remove_custom` | `{name, force?}`: removes a custom visual's package, files and AppSource reference; refused while visuals use it unless `force` (they stay as placeholders) |
| `visual.scaffold` | `{folder, name, display_name?, guid?, description?, author?, data_roles?, format_options?, overwrite?, template?}`: writes a custom visual project (`template: spec`: the BIcraft Spec visual's own sources, docs/formats/spec-visual.md) (`pbiviz.json`, `capabilities.json` with the roles `name:Grouping\|Measure\|GroupingOrMeasure` and format options `object.property:bool\|color\|numeric\|text` chosen, `src/visual.ts`, `style/visual.css`, an icon); no session change (docs/formats/pbiviz.md "Visual projects") |
| `visual.build` | `{folder, out?, minify?, source_map?}`: compiles the project's TypeScript and bundles it into one script with swc, no Node (`dist/visual.js`), after the project's own scripts `pbiviz.json` `externalJS` names; npm packages, web addresses, import cycles, LESS and `.tsx` are refused with their file and line; types are not checked. `minify`: shorter local names, no comments (licences stay) or spaces; `source_map`: the script ends with its source map, sources included |
| `visual.pack` | `{folder, out?, minify?, source_map?}`: builds the project and writes `dist/<guid>.<version>.pbiviz`, which `visual.import_custom` reads (`bicraft-cli visual new\|build\|pack` on the command line; `--minify`, `--source-map`); it carries the texts of the `.resjson` files and of those `pbiviz.json` `stringResources` names ([formats/pbiviz.md](../formats/pbiviz.md) "Visual projects") |
| `visual.export_bicraft_visual` | `{name, out}`: writes the `.pbiviz` of one of BIcraft's nineteen visuals (`name`: its name or guid, a list, or `all`; `out`: the `.pbiviz` file for one visual, else a folder of `<guid>.<version>.pbiviz` files), the package BIcraft embeds, for Desktop's Import a visual from a file and for organizational visuals; needs no open file and leaves the session as it is (`bicraft-cli visual export NAME... \| --all [--out F\|DIR]`) |
| `visual.set_spec` | `{page, visual, spec}`: draws the visual from a declarative chart spec (an object or its JSON text, at most 32 KB): marks `bar`, `line`, `point`, `area`, `text`, `rule`, `rect` whose `x`, `y`, `x2`, `y2`, `color`, `size` and `label` read `category` and `value` / `value.N` (the visual's measures in order), band, linear and time scales, axes, gridlines, palette, legend; every error names its place. Embeds the BIcraft Spec custom visual (built from BIcraft's TypeScript by its own bundler) when missing or older, turns the visual into one (its first column to `category`, the second to `facet`, the small multiples, measures to `values`) and stores the spec in its `spec.json` property: Power BI draws it with the visual's script, `report.render`, PDF export and the app with the same layout (docs/formats/spec-visual.md) |
| `visual.spec_template` | `{kind?}`: read-only; a starting spec (`bar`, `line`, `area`, `point`, `scatter`, `combo`, `text`, `rule`) with the roles and fields a spec reads |
| `visual.set_bicraft_visual` | `{page, visual, kind, options?}`: turns the visual into one of BIcraft's own chart visuals, `histogram` (roles `values`, `frequency`), `bullet` (`category`, `value`, `target`, `bands` up to 4, `maximum`, `tooltips`), `box_plot` (`category`, `sample`, `value`: quartiles, whiskers at 1.5 IQR, outliers) or `dumbbell` (`category`, `start`, `end`, `tooltips`; `style.slope` draws a slope chart); embeds its package (built from BIcraft's TypeScript by its own bundler) when missing or older, moves columns to its grouping roles and measures to its measure roles (`dropped`: the rest) and sets its checked format options (`{bins: {count: 20}}`, null removes one). Power BI draws it with the visual's script, `report.render`, PDF export and the app with the same layout (docs/formats/bicraft-visuals.md) |
| `page.remove` | `{page}`: also removes its visuals; the last page cannot be removed |
| `page.rename` | `{page, display_name}`: the display name; the page name (folder) never changes |
| `page.move` | `{page, index}`: 0-based |
| `page.set_active` | `{page}`: the page the report opens on |
| `page.set_landing` | `{page}` or `{clear: true}`: the landing page, which the report always opens on for every reader (`pages.json` `landingPageName`, pagesMetadata 1.1.0), over the active page; refused on a legacy layout; removing the page clears it. The snapshot's `report.landing_page` names it |
| `page.set_direction` | `{page, direction: none\|auto\|ltr\|rtl, visual? \| visuals?}`: the reading direction of the page, or of the visuals named, whose own wins over the page's. By default none is set: a page is drawn from left to right whatever the model's language, a visual as its page; `none` removes a direction, `auto` follows the model's language. Kept as an annotation BIcraft owns, and as a mark that the copies made in Power BI Desktop keep; refused on a legacy layout. Returns `right_to_left` for the page and each visual named, and in `note` that Power BI Desktop shows such a report from left to right, which `file.save` and `file.save_as` say in `warnings` ([right-to-left.md](../dev/right-to-left.md)) |
| `report.turn_for_desktop` | `{on?}`: an option of the report, off by default; without `on`, what it is. On, a save writes the visuals and pages read from right to left turned with the settings Power BI Desktop has, so that Desktop shows them so too; the session keeps the author's order, and opening the file turns it back with the edits made in Desktop. Refused on a legacy layout. Returns `on`, `changed`, `right_to_left` (how many visuals) and `not_turned`: `[{page, visual, type, title?, whole, stays: [what], instead?}]`, what Desktop leaves from left to right, which `file.save` and `file.save_as` give too, with a line per visual in `warnings` ([right-to-left.md](../dev/right-to-left.md#stage-2-the-file-turned-for-desktop)) |
| `visual.set_position` | `{page, visual, x?, y?, z?, width?, height?}` |
| `visual.move` | `{page, visuals: [{visual, x?, y?, width?, height?}], within_page?}`: several visuals in one step (a drag on the canvas, the Format pane's Size and position card); a group's members follow it; a rectangle off the page is a warning, refused with `within_page: true` |
| `visual.place` | `{page, visual, col, row, col_span?, row_span?, grid?: {columns?, rows?, margin?, gutter?}}`: puts a visual on a grid cell (see *Layout*) |
| `page.arrange` | `{page, layout?, visuals?: [name \| {visual, place?}], dry_run?}`: lays out a page on shelves or a grid (see *Layout*) |
| `visual.unbind` | `{page, visual, role, field? \| index?}`: without either, empties the role |
| `visual.remove` | `{page, visual, visuals?}`: `visuals: [names]` go in the same step; a group goes with its members |
| `visual.set_title` | `{page, visual, title, visuals?}`: `"text"`, `{text?, show?, font_size?, color?, alignment?, bold?, italic?, underline?, font_family?}`, or `null` (see "Visual properties"); `visuals: [names]` titles those visuals of the page too, in one step |
| `visual.set_sort` | `{page, visual, field, direction?: "asc"\|"desc", then?: [{field, direction?}]}`: `then` orders the ties, in turn (10 fields at most); `field: null` removes the sort |
| `visual.filter` | `{page, visual, field, in \| not_in \| op + value \| conditions + logic? \| top + by + direction? \| relative, hidden?, locked?}`: adds the filter, or replaces the one on that field; `{page, visual, card, hidden?, locked?}` sets the lock and the eye of a card named by `card` |
| `visual.clear_filters` | `{page, visual, field? \| card?, keep_cards?}`: every visual-level filter, those on one field or one card; `keep_cards: true` keeps the cards and clears their conditions |
| `visual.format` | `{page, visual, background?, border?, padding?, shadow?, header?, alt_text?, subtitle?, data_labels?, legend?, x_axis?, y_axis?, objects?, visuals?}`: `visuals: [names]` formats those visuals of the page too, in one step, all or none (the Format pane over several selected visuals) |
| `visual.props` | `{page, visual, layout?: "desktop"\|"mobile"}`: read-only; the visual's `props` (title, sort, filters, format, series, conditional), as the phone layout draws them with `"mobile"` |
| `visual.copy_format` | `{page, from, to: name \| [names], to_page?}`: the format painter, in one undo step: each target gets the source's formatting objects its type has, but the title and subtitle text, data label display units and decimals, axis start and end, the legend's title text, its fields, filters, size, position, alt text and action; colours and labels set for one field's values only when the target binds that field ([formats/format-painter.md](../formats/format-painter.md)). Returns `{page, from, changed, changes: [{visual, objects}]}` |
| `visual.series` | `{page, visual, target, color?, labels?, line?, objects?, clear?}` or `{page, visual, series?, colors?}`: per-series / per-category formatting (see "Series and conditional formatting") |
| `visual.heat_grid` | `{page, rows, columns, measure, x?, y?, width?, height?, title?, scale?: auto\|one\|two, low?, middle?, high?, middle_value?, figures?: auto\|shown\|hidden, totals?: false, order?: auto\|keep, week_start?: auto\|monday\|sunday\|saturday}`, or `{page, visual, …}` on a visual of two columns and one value: a matrix coloured by its values (see "A heat grid") |
| `visual.conditional` | `{page, visual, target?, series?, occurrence?, apply_to?, rule}` (`rule: null` removes) or `{page, visual, conditional: [...]}` |
| `visual.set_data_format` | `{page, visual, role, field? \| index?, type?: auto\|general\|whole\|decimal\|percentage\|currency\|scientific\|date\|custom, format?, decimals?, thousands?, currency_symbol?, date_format?}`: Format pane › General › Data format, a format string for this visual only, written as the projection's `format` (the model is not changed; `auto` or `format: null` removes it); the preview's data column takes it as `format_string` ([formats/sparklines.md](../formats/sparklines.md)) |
| `visual.add_sparkline` | `{page, visual, y, summarization?, x, chart_type?: line\|column, color?, width?, markers?: [highest, lowest, first, last, negative, isolated, all], marker_color?, marker_shape?, marker_size?, apply_calculation_group_to?: point\|sparkline}`: a sparkline in a table or matrix (at most 5), a `SparklineData` projection in Values and an `objects.sparklines` entry selected by its queryRef; the preview gives each row `{"sparkline": [[x, y], …]}` (at most 52 points) ([formats/sparklines.md](../formats/sparklines.md)) |
| `visual.edit_sparkline` | `{page, visual, index?, y?, summarization?, x?, …look}`: changes a sparkline's axes or look, keeping its queryRef; `visual.unbind` removes it |
| `visual.options` | `{visual_type?, object?}`: read-only; the formatting catalog (see "Visual formatting catalog") |
| `visual.axis` | `{page, visual, axis: "x"\|"y"\|"y2", show?, title?, title_text?, min?, max?, min_measure?, max_measure?, start_at_zero?, scale?: "linear"\|"log", gridlines?, display_units?, precision?, font_size?, color?, invert?, type?, clear?}` (see "Chart specifics"); `visuals: [names]` formats those visuals' axis too, in one step. |
| `visual.analytics` | `{page, visual, lines: [...] \| null}`: the complete list of constant / average / min / max / median / percentile / trend / forecast lines, error bars, the scatter's ratio line and symmetry shading |
| `visual.small_multiples` | `{page, visual, field?, rows?, columns?, title?}`; `{field: null}` alone removes them |
| `visual.tooltip_page` | `{page, visual, tooltip_page: page \| "default" \| "none", visuals?}`: `visuals` as `visual.format`'s |
| `page.set_type` | `{page, type: "report"\|"tooltip"\|"drillthrough", fields?, keep_all_filters?, cross_report?, back_button?, width?, height?, hidden?}` |
| `page.interactions` | `{page, rules: [{source, target, type: "filter"\|"highlight"\|"none"\|"default"}], clear?}` |
| `report.settings` | `{default_interaction?: "highlight"\|"filter", drill_filters_other_visuals?, export_data?: "AllowSummarized"\|"AllowSummarizedAndUnderlying"\|"None", persistent_filters?, personalize_visuals?, cross_report_drillthrough?, filter_pane_visible?, allow_change_filter_types?}`: Desktop's Report settings of the current file (`docs/formats/pbir.md` "Report settings"): the report's interaction defaults, persistent filters, personalize visuals, cross-report drillthrough, the Filters pane's visibility to readers, whether readers may change filter types, and its Export data setting (`settings.exportDataMode`: what readers may export; a report without one allows summarized data, as Desktop's new reports; `visual.export_data` honours it, the snapshot shows it as `report.export_data_mode` and `report.settings.export_data_mode`); also `hide_visual_header` (a reader's window then has no visual header), `filter_pane_search` (false: the Filters pane has no search box), `comments`, `modern_visual_header`, `enhanced_tooltips`, `scaled_tooltips`, `filter_pane_hidden_in_edit_mode`, `pages_position`, `automated_insights`, `default_aggregate_names`, `developer_mode`, `query_limit`, `custom_memory_limit`, `custom_timeout_limit`, `default_perspective`, `locale`, `display_units_none`, `field_parameter_skip_levels` for the other `ExplorationSettings` keys (G63); no parameters reads them |
| `report.pause_visuals` | `{paused?: bool (default true)}`: Optimize › Pause visuals (`settings.pauseQueries`, saved): paused visuals keep their last data, marked `pending`, until `report.refresh_visuals` or a resume; a change of pure formatting (a literal or theme colour, a font size, bold) shows at once, not pending |
| `report.refresh_visuals` | `{}`: Optimize › Refresh visuals: the next view evaluates every visual once; read-only |
| `visual.refresh` | `{page, visual}`: a paused visual's own Refresh: the next view evaluates that visual once, the others staying paused; read-only |
| `report.add_apply_all_slicers` | `{page, x?, y?, width?, height?}`: Optimize › Apply all slicers: an Apply all slicers button on the page, as `button.add {kind: apply_all_slicers}` inserts it |
| `report.query_reduction` | `{preset?: "query_reduction"\|"interactivity", disable_cross_highlighting?, slicers?: "instantly"\|"apply_button", filters?: "instantly"\|"apply_buttons"\|"single_button"}`: Optimize › Optimization presets (`slowDataSourceSettings`); the viewer honours the default interactions being off |
| `visual.drill_filter` | `{page, visual, apply_to: "page"\|"visual"\|"default"}`: Desktop's "Apply drill down filters to" (`drillFilterOtherVisuals`); `default` removes it, and the drill then stays in the visual (Desktop 2.160.1151.0 does not read the report's setting for it) |
| `view.keep_drill` | `{page?, visual?}`: writes the reader's drill and matrix expansion into the report as Desktop saves them (`active` flags, `howCreated: Drill` filters, `expansionStates`) |
| `visual.expand` | `{page, visual, role?, path? \| level? \| all? \| step?, collapse?}`: expands or collapses an authored matrix (Selection, Entire level, All, or the header steps `expand_all`, `next`, `up`) and writes its `active` flags and `expansionStates` as Desktop saves them; undoable |
| `visual.order` | `{page, visuals: [front to back]}` or `{page, visual, to: "front"\|"back"\|"forward"\|"backward"}` |
| `visual.mobile` | `{page, visual, x, y, width, height, snap?}` or `{page, visual, layout: null}` or `{page, visuals: [{visual, x?, y?, width?, height?, layout?}]}`, several in one step (`snap: true`: on the phone grid of Power BI Desktop, 18 × 20 cells inside its 324 width) |
| `identity.list` | `{}`: read-only; the visual identities (the ready ones, those the report keeps), the report's `current` one, the images it keeps as fills and grounds, and every setting with what it takes ([formats/visual-identity.md](../formats/visual-identity.md)) |
| `identity.apply` | `{name? \| settings?, page?, visual?, others?, images? \| image_data?}`: draws every BIcraft visual of the report in an identity, by its theme, or one visual alone; `others` (default true) gives the other visuals the colours, fonts and background a report theme has; `Plain` takes it back. Returns the packages brought up to date and the `fonts_missing` with the one drawn instead. `images` (paths) or `image_data` (`[{name, data}]`) bring the images its settings name (`fills.image1`, `ground.image`), as for `visual.format` ([an image of one's own](../formats/visual-identity.md#an-image-of-ones-own)) |
| `identity.save` | `{name, settings? \| page?, visual?}`: keeps an identity in the report under a name: settings, a visual's, or the current one |
| `identity.delete` | `{name}`: one the report keeps |
| `identity.import` | `{path, name?}`: keeps the identity of a JSON file (at most 64 KB, 1 MB with its images); what is no setting is in `ignored` |
| `identity.export` | `{name, path, overwrite?}`: writes one to a JSON file |
| `visual.propose_icons` | `{page, visual}`: read-only; an icon for each value of a BIcraft visual whose words say one, in seven languages, and the values without; give `icons` to `visual.icons` as `values` |
| `visual.icons` | `{page, visual, values?: {value: icon \| {icon, color?} \| null}, column?, others?, rules?: [{if, n?, to?, icon, color?}], place?, size?, gap?, ink?, color?, disc?, disc_color?, repeat?, clear?}`: puts icons beside the values of a BIcraft visual; what is not given stays ([formats/visual-identity.md](../formats/visual-identity.md#icons)) |
| `zones.same` | `{page, visual, visuals?, as}`: gives BIcraft's visuals the zones of another (title, legend, chart, axes, notice: [formats/visual-zones.md](../formats/visual-zones.md)); one visual's own are `visual.format` on `idTitleZone`, `idLegendZone`, `idChartZone`, `idAxesZone`, `idNoticeZone` |
| `zones.align` | `{page, visual, visuals}`: gives several of BIcraft's visuals one chart zone, so that their axes line up |
| `theme.get` | `{}`: read-only; the custom theme (file, JSON, schema `issues`), the base theme reference, and the `resolved` colors and fonts the viewer uses (see "Report themes") |
| `theme.set` | `{theme \| builtin, force?}`: install a custom theme (a theme JSON object or its text, or `builtin`, the id of one of BIcraft's own that `theme.get` lists), replacing the current one |
| `theme.import` | `{path, force?}`: the same from a theme JSON file (at most 4 MB; BOM and CRLF accepted) |
| `theme.export` | `{path, overwrite?}`: read-only; writes the custom theme file (else the embedded base theme) |
| `theme.remove` | `{}`: back to the base theme; the theme file and its resource item go too |
| `theme.set_colors` | `{data_colors?, background?, foreground?, table_accent?, good?, neutral?, bad?, maximum?, center?, minimum?, force?}` |
| `theme.set_text_classes` | `{callout?, title?, header?, label?, largeTitle?, …: {font_face?, font_size?, color?, font_weight?} \| null, force?}`: theme text classes |
| `theme.set_visual_style` | `{visual_type ("*" = every visual), object, property, value, state?, force?}`: a `visualStyles` default |
| `theme.customize` | `{name?, data_colors?, background?, …, minimum?, text_classes?: {label?, title?, callout?, header?, …}, styles?: [{visual_type, object, property, value, state?}], force?}`: the Customize theme dialog's Apply: the name, colours, text classes and visual styles in one edit (one undo step), each part checked as the three commands above check it |
| `edit.undo` | `{steps? (default 1), anyone?: bool}`: undo the caller's last edits (with `anyone`, the last edits whoever made them); returns `{undone: [{label, commands, at_ms}], can_undo, can_redo, dirty, report_dirty}` |
| `edit.redo` | `{steps? (default 1), anyone?: bool}`: redo what `edit.undo` undid; any new edit clears what its author can redo |
| `edit.history` | `{anyone?: bool}`: read-only; `{undo, redo}` (the caller's steps, next first; with `anyone` everybody's, each with `yours`), `can_undo`, `can_redo`, `bytes` (estimated snapshot memory) and `limits` |
| `model.get` | `{detail?: "summary" \| "full", culture?}`: read-only; the model with every property it holds (see *Model reads*; `culture`: see *Translations*) |
| `table.get` / `column.get` / `measure.get` | `{name}` / `{table, name}` / `{name, table?}`, each with `culture?`: read-only; one object with every property |
| `culture.add` / `culture.remove` | `{name}`: add an empty culture (e.g. `fr-FR`) / remove one with its translations (see *Translations*) |
| `translation.set` | `{culture, object, property: "caption" \| "description" \| "display_folder", value \| null}`: set or remove one translated property |
| `translation.list` | `{culture?}`: read-only; the cultures and every translated property |
| `translations.export` | `{out?, format?: "csv" \| "xlsx", cultures?: [name], missing_only?}`: read-only without `out`; the translation spreadsheet (see *Translations*) |
| `translations.import` | `{path \| data, format?, preview?}`: reads the spreadsheet back and sets its translations in one undo step (see *Translations*) |
| `view.set_culture` | `{culture \| null}`: captions in that culture in the viewer snapshot and `report.render` (which also takes `culture` for one call) |
| `view.set_language` | `{ui_language}`: the UI language of the text Power BI Desktop generates (auto titles "Total by Region" / "Total par Region", implicit-measure names "Sum of X", "(Blank)", "Total", slicer "All" / "Multiple selections") in the viewer snapshot and `report.render`; a BCP 47 tag, phrase tables for en, fr, de, es, it, nl, pt, ja, zh (simplified characters), other languages use English; default en-US. Desktop uses its own UI language, not the model culture. See [interface.md](../dev/interface.md#language-of-the-texts-in-a-visual) *UI language* |
| `relationship.list` | `{table?}`: read-only; every relationship with cross filtering, cardinalities, activity and security filtering |
| `model.data_state` | `{}`: read-only; when the open project's rows were read, and why they are out of date ([data-sources.md](../formats/data-sources.md#the-rows-a-project-keeps-g270)) |
| `model.forget_data` | `{project?, cache?}`: removes the rows the project keeps, or the user's cache of loaded tables; not undone |
| `model.storage_stats` | `{table?, columns?, segments?, row_number?}`: read-only; VertiPaq sizes from the stored data (see *Storage statistics and VPAX*) |
| `query.export_template` | `{path, name?, description?, overwrite?}`: the model's queries, parameters and groups as a Power Query template (`.pqt`) ([formats/import-sources.md](../formats/import-sources.md)) |
| `source.export_pbids` | `{path, query?, mode?, overwrite?}`: a query's data source as a `.pbids` file, without credentials |
| `model.export_vpax` | `{path, overwrite?, model_bim?}`: writes a VPAX file for VertiPaq Analyzer / DAX Studio; also `bicraft-cli vpax PATH OUT.vpax` |

`table.rename`, `column.set`, `column.rename`, `measure.set`, `measure.rename` and `measure.move` also
take `update_report: true` (see below).

**Bookmarks.** A bookmark is named by its name or display name, a group too.

| Command | Params |
|---|---|
| `bookmark.list` | `{}`: read-only; the bookmarks in order, their group, options, target visuals and page |
| `bookmark.capture` | `{display_name, group?, data?, display?, current_page?, visuals?: [name], key?}`: the state of the page shown (`view.interact` `page`, else the page the report opens on), as a new bookmark |
| `bookmark.update` | `{bookmark}`: captures the state of the page shown again, keeping the bookmark's name and options |
| `bookmark.set` | `{bookmark, display_name?, data?, display?, current_page?, visuals?, group?, index?}`: renames it, changes what it applies, or moves it |
| `bookmark.apply` | `{bookmark}`: its page, hidden visuals, filters and slicers (the slicers synced with these on other pages too), as one undo step |
| `bookmark.remove` | `{bookmark}`: a bookmark, or a group with its bookmarks |
| `bookmark.group` | `{bookmarks: [name], display_name}`: a new group, in the place of the first one |
| `bookmark.ungroup` | `{group}`: the group goes, its bookmarks stay |
| `bookmark.rename_group` | `{group, display_name}` |

**Arranging visuals.** `visuals: [name]` takes several where `visual` takes one.

| Command | Params |
|---|---|
| `visual.align` | `{page, visual? \| visuals?, to}`: `left`, `center`, `right`, `top`, `middle`, `bottom`, `distribute_horizontal` or `distribute_vertical`; one visual aligns to the page |
| `visual.group` | `{page, visuals, display_name?}`: a group around two visuals or more |
| `visual.ungroup` | `{page, visual}`: a group, or a visual inside one |
| `visual.rename_group` | `{page, group, display_name}` |
| `visual.set_hidden` | `{page, visual? \| visuals?, hidden}`: a group hides its members with it |
| `visual.tab_order` | `{page, visuals}`: the keyboard's order; visuals not listed keep theirs |
| `visual.cut` | `{page, visual? \| visuals?}`: `visual.copy`, then the visuals are removed |
| `visual.paste` | `{page, clip, x?, y?, mobile?, fields?}`: a clip of `visual.copy`. `fields: [{from, to}]` shows this report's fields instead of the clip's (`clip.fields` lists them; `to: null` takes one out). Answers `replaced`, `filters_removed`, `missing` (the fields this model lacks, with their type and one of the same name if there is one) and `installed` (BIcraft visuals whose package came along) |
| `visual.replace_fields` | `{page, visual, fields: [{from, to}]}`: a visual already on a page shows other fields and keeps its look: labels, sort, reference lines, colours ([inspiration.md](../inspiration.md)) |
| `shape.add` | `{page, shape, x?, y?, width?, height?}`: a shape (`rectangle`, `oval`, `line`, `arrow`…), its fill and outline through `visual.format` |
| `visual.mobile_format` | `{page, visual, …}`: the settings of `visual.format` for the phone layout only; `clear: true` removes them |
| `visual.set_events` | `{page, visual, table, date?, title?, end?, kind?, detail?, link?, calendar?}`: the events of a table over the curve of a BIcraft Line / Area+, through a hidden text measure it writes in the table; columns named Date, Title, End, Kind, Detail and Link are found by themselves; `visual.unbind {role: "events"}` takes them away |
| `visual.add_event` | `{page, visual, date, title, end?, kind?, detail?, link?, calendar?, table?}`: one event more, a row of the visual's table entered as data, made on the first use; one undo step |
| `visual.toggle_node` | `{page, visual, id}`: folds or unfolds a node of a BIcraft Org Chart, saved in the report |

**Fields of a visual.** `field` or `index` (its place in the role) says which one.

| Command | Params |
|---|---|
| `visual.set_aggregation` | `{page, visual, role, field? \| index?, aggregation, force?}`: `Sum`, `Avg`, `Count`, `Min`, `Max`, `CountNonNull`, `Median`, `StandardDeviation`, `Variance`, or `null` for the column itself |
| `visual.rename_field` | `{page, visual, role, field? \| index?, name}`: its name on this visual; `null` restores the field's own |
| `visual.show_value_as` | `{page, visual, role, field? \| index?, as}`: `percent_of_grand_total`, `percent_of_column_total`, `percent_of_row_total` or `none` |
| `visual.show_items_no_data` | `{page, visual, role, show}` |
| `visual.calculation.add` | `{page, visual, expression, name?, role?, hidden?, force?, preview?}`: a DAX expression over the visual's own fields and axes (`RUNNINGSUM`, `PREVIOUS`, `COLLAPSE`…) |
| `visual.calculation.set` | `{page, visual, name, expression?, new_name?, hidden?, force?, preview?}`: changes it, or hides or shows any field of the visual |
| `visual.calculation.remove` | `{page, visual, name, force?}`: refused while another one uses it, unless `force` |

**Filters and slicers of the report.** A filter on one visual is `visual.filter`.

| Command | Params |
|---|---|
| `page.filter` | `{page, field, …}`, then a condition as `visual.filter` takes it (`in`, `not_in`, `op` and `value`, `conditions` and `logic`, `relative`), `hidden?`, `locked?`; without a condition, an empty card |
| `report.filter` | `{field, …}`: the same on every page |
| `filter.order` | `{level: visual \| page \| report, page?, visual?, field?, to?, sort?}`: moves a card, or sorts them `ascending`, `descending` or `custom` |
| `page.format_filter_pane` | `{page, card?: pane \| available \| applied, reset?, background_color?, …}`: the look of the Filters pane or of its cards |
| `column.values` | `{table, column, search?, limit?}`: read-only; a column's distinct values, for a filter's list |
| `slicer.sync_list` | `{}`: read-only; the slicers of every page and their sync groups |
| `slicer.set_sync` | `{segments: [{page, visual}], group, field_changes?, filter_changes?}`: `group: null` takes them out |

**The session and its measurements.**

| Command | Params |
|---|---|
| `session.revision` | `{}`: `{revision, dirty, report_dirty}`; `run_command` and `batch` take `expected_revision` ([web-deployment.md](web-deployment.md)) |
| `view.set_as_of` | `{as_of}`: the date `TODAY()`, `NOW()` and relative filters use in previews; `null`: the clock |
| `view.set_direct_query` | `{allow_connectors, max_rows?, max_age_seconds?}`: lets this session read DirectQuery tables from the sources named (`[]` stops); a source query that returns more than `max_rows` rows (default 1,000,000) is refused. The rows are kept until a refresh, or read again once older than `max_age_seconds` (0 to 86400, default 0: never by age). Never saved; on a server the sources also need its network setting |
| `view.kept` | `{kind?, keep?, forget?, limit_mb?}`: what BIcraft keeps on this computer between sessions (`tables`, `aggregations`, `last_state`, `checked_files`): the room each takes, this user's settings, and its removal; without parameters, only reads. No command ever gives a value of a kept last state ([memory-and-files.md](../dev/memory-and-files.md#what-is-kept-on-this-computer)) |
| `env.list` | `{env_file?}`: read-only; the profiles of `bicraft.env.yaml` ([sources-env.md](../dev/sources-env.md)) |
| `dax.memory` | `{budget?, query_budget?}`: the memory DAX queries may keep and use, and what is held ([memory-and-files.md](../dev/memory-and-files.md#the-settings)) |
| `dax.aggregations` | `{enabled?, build?}`: the aggregations BIcraft derives from the report, kept in memory and, between sessions, in this user's cache folder (`view.kept`) ([engine.md](../dev/engine.md#report-derived-aggregations)) |
| `perf.start` / `perf.stop` / `perf.clear` | `{}`: the Performance analyzer's recording of BIcraft's own times; `perf.refresh` evaluates a page afresh and `perf.results` reads the events, each with its totals and its five slowest storage requests (`requests: true`: all of them) |
| `perf.render` | `{page, times}`: the drawing times the app measured |
| `perf.export` | `{out}`: the recording as a JSON file |
| `about.diagnostics` | `{}`: what to paste in a bug report; never a path or a name |
| `about.licenses` | `{}`: the licence and the third-party notices; also `bicraft-cli licenses` |

`bicraft-cli describe ID` prints any command's parameters; `list_commands` returns the same text.

## Buttons, shortcuts and forms

Every command declares where its button lives in the app (ROADMAP M11.1, AGENTS.md §9); the full
table is [commands-ui.md](../agents/commands-ui.md), generated by `cargo xtask commands-ui`. Each entry of
`list_commands {detail: true}` (and `bicraft-cli commands --detail`, `bicraft-cli describe ID`) carries, next
to `id`, `label` and `params`:

- `place`: `{kind: "ribbon", tab, contextual, group, label, icon}`, `{kind: "title_row", label,
  icon}`, `{kind: "pane", pane, label, icon}` (the pane or view whose own controls run it, such as
  "Filters pane"), `{kind: "menu", menu: page |
  visual | model_object | query_editor, label, icon}` (`query_editor`: the Power Query editor
  window's own ribbon and menus) or `{kind: "palette", label, icon}`. Tabs: `file` (the
  backstage), `home`, `insert`, `model`, `design`, `analyze`, `view`, `optimize`, and the
  contextual `format`, `visual`, `table`, `measure`.
- `shortcut`: a key chord such as `"Ctrl+S"` or `"F5"`, or null; unique across commands
  (Ctrl+Shift+P stays the palette's).
- `needs`: what the session must hold before the button is enabled: `file`, `saved_report_file`,
  `project`, `refreshable`, `model`, `report`, `no_report`, `data`, `stats`, `undo`, `redo`.
- `form`: the parameters as a schema the palette builds its form from: `[{name, kind, required,
  object?, values?, default?}]`, `kind` one of `text`, `name` (an existing object; `object` says which:
  `table`, `column`, `measure`, `page`, `visual`, `data_role`, …), `field` (`Table[Column]`,
  `[Measure]`), `dax`, `m`, `code` (DAX or M), `path`, `paths`, `path_or_text`, `bool`,
  `integer`, `number`, `enum` (`values`), `color`, `list`, `json`. Path parameters are exactly
  those the server policy resolves.
- `not_undone`: for a command that changes something `edit.undo` does not bring back (a file written,
  rows replaced by a refresh, a setting of the session), a sentence that says so; absent otherwise. The
  short answer of `list_commands` gives it beside the parameters, and the app shows it in the button's
  tooltip and in the command's form.
- With a session (the MCP `list_commands` tool): `enabled` and, when false, `disabled_reason`,
  from the needs, the server policy and the caller's role (`Session::command_enabled`, no side
  effects). Without one (`bicraft-cli commands --detail`) both are absent.

## Explicit data cache (`cache_abf`)

A PBIP project's data comes from its own `<Name>.SemanticModel/.pbi/cache.abf` or from its last `model.refresh`,
whichever is newer for each table. To let a
throwaway copy of a project (without `.pbi`) read the original's cache without copying or linking
it, name the file explicitly:

- `file.open {path, cache_abf}` sets it for the session (another `file.open` resets it);
  `file.set_cache_abf {cache_abf: path|null}` changes it later (null: the project's own again) and
  returns `{cache_abf, project_cache_abf}`; `file.inspect` shows it.
- `dax.evaluate`, `report.render`, `model.storage_stats` and `model.export_vpax` also take a
  `cache_abf` parameter for that one command (MCP `evaluate_dax_query` and `render_page` too).
- CLI: `--cache-abf CACHE.abf` on `dax-query`, `render`, `vpax` and `view`. (`analyze` reads no
  data, so it has none.)
- The explicit file wins over the discovered one. It must exist and be readable: a missing file is
  an error, never a silent fallback, also when it disappears after it was set. It is opened
  read-only and never written or copied: `file.save` writes only the model and report, and
  `file.save_as` refuses a project whose cache would land on it. A `file.save_as` to a new file,
  `project.new` and `model.new` drop it. Only a PBIP takes one (a PBIX keeps its data inside).
- `model.storage_stats` reports `source: "cache_abf"`; `dax.evaluate` reports `data_source:
  "cache.abf"`.

## Refreshing data with BIcraft (`model.refresh`)

`model.refresh {tables?, schema?, allow_connectors?, external_links?, data_root?, force?, backup?, full?, apply_refresh_policy?, effective_date?, partitions?, hold?}` (MCP
`refresh_model`, CLI `bicraft-cli refresh PATH [--allow-connector databricks]... [--table T]...
[--external-links | --no-external-links] [--data-root DIR] [--backup] [--full] [--apply-refresh-policy]
[--effective-date YYYY-MM-DD] [--partition NAME]...`; the ribbon's Home › Refresh and F5, a table's
right-click "Refresh data" in the Data pane and the model diagram) refreshes an open **PBIX
file's** or **PBIP project's** import tables without Power BI Desktop. The sources run the same
way for both; where the rows go differs (*On a PBIX* below):

- M partitions run in BIcraft's Power Query evaluator; `DateTimeZone.UtcNow()` is the refresh
  time; files only under `data_root`, which stays the session's once the refresh succeeds (as an import's
  does): the next refresh needs none. In the app, a refresh that names no folder asks for it
  ([interface.md](../dev/interface.md#files-a-refresh-reads)).
- **Unchanged queries are reused** ([formats/data-sources.md](../formats/data-sources.md), *Cache
  between refreshes*). An import table whose M, the queries and parameters it references, the
  refresh's options and the local files and folders it read (size and modification time) did
  not change since the last refresh keeps its rows and is listed in `reused`; a query that reads
  a connector or the clock always runs. `full: true` (CLI `--full`; the `full` box of Refresh's form,
  command palette, Shift+Enter on Refresh) runs every query again.
- **Rows held in memory** (2026-12-29, G854). A model in no file has no place for the rows of a database: `model.refresh` reads them
  and the session holds them (`held: true`, `written: false`), as `table.import` with `load: true` does. Questions read them where they are, no
  file is written before the first answer. A save writes them as a refresh of the file would, without asking the database again. In a PBIP project, `hold: true` with `tables` does the same for tables it has no rows of
  yet (Get data's Load asks for it): `file.save` writes them into `.pbi/bicraft-data.bin`, and `model.data_state` says `held` until then. A PBIX does so too for the tables its `DataModel` has no rows of (2026-12-31, G618). A project that keeps values computed from its rows, or takes
  its relationships from the sources, is refreshed in its file whatever `hold` says. The rows follow a new name of the table or of a column; another query or
  type leaves them out. They count against `BICRAFT_MEMORY_LIMIT` and never give way: a table that needs more than three quarters of it is refused, with the way through a file
  (`file.save_as` with `empty_tables: true`, then `model.refresh`). A session that ends without a save loses them. Not in server mode.
- **Incremental refresh policies** ([formats/model-objects.md](../formats/model-objects.md#the-policy-applied)).
  `apply_refresh_policy: true`, once, gives a table with a policy its partitions by period; from then on
  each refresh reads its refresh period only (all of it, or what detect changes finds), merges the periods that closed
  and removes those out of the archive. `effective_date` stands for the current date; `partitions` with one table
  reads those partitions again whole; `apply_refresh_policy: false` reads all, changing none. The table's entry
  in `tables` has `policy: {effective_date, partitions: [{name, start, end, granularity, rows, refreshed_at,
  read}], removed}`, `read` the ranges asked of the source.
- **Scope** ([formats/data-sources.md](../formats/data-sources.md), *Refresh scope*). Without
  `tables`, a table whose Include in report refresh is off (`excludeFromModelRefresh`,
  `query.set_refresh`) is skipped and keeps its rows; naming it refreshes it. `model.refresh`
  alone is Desktop's "data only": the rows load into the columns the model has. `schema: true`
  is "schema and data": each table's columns first follow its query's (as below), then the rows
  load; the result's `schema: {tables: [{table, added, removed, retyped}], unchanged}` lists the
  column changes. **`model.refresh_schema {tables?, data_root?, allow_connectors?}`** (ribbon
  Home › Refresh schema) is "schema only": each query is read for its columns and types without
  its rows (`Table.Schema(Table.FirstN(query, 0))`), new columns are added, columns the query no
  longer gives removed (refused while a relationship uses one), changed types taken; one undo
  step, no rows loaded (`rows_loaded: false`, a warning says the rows come at the next data
  refresh). Returns `{tables, unchanged, skipped, rows_loaded, warnings}`.
- **Connectors only when allowed.** `allow_connectors: ["databricks"]` lets bicraft-cli run
  `DatabricksMultiCloud.Catalogs` / `Databricks.Catalogs` through the Databricks SQL Statement
  Execution API of the SQL warehouse in the query's HTTP path, on the host the query names and no
  other, but for results over 25 MB: they come from the workspace's cloud storage, by links that hold
  a few minutes, without the token. `external_links` says whether they may (`source.load`, `table.import`,
  `query.preview` and `view.set_direct_query` take it too), else the workspace's own setting
  (`source.credentials {kind: "databricks", server, external_links}`, for the session), else
  `BICRAFT_DATABRICKS_EXTERNAL_LINKS`, else yes on the user's computer and no in server mode. Refused, such a
  result fails with a message that says so. Without `allow_connectors` a query that reads an external source fails as before, and the
  error says to pass `allow_connectors`. Column selections, simple row filters and row limits
  fold into the SQL; the rest runs locally. The names not described below are `sqlserver`, `web`, `odata`,
  `sharepoint` and `hdfs` (*Get data*).
- **Token.** A token `source.credentials {kind: "databricks", server, token}` keeps for the
  workspace host comes first (in the session's memory only; Get data › Databricks sets it;
  refused in server mode); else it is read from `BICRAFT_DATABRICKS_TOKEN` in the environment of
  the process (the MCP server's, the CLI's); the CLI asks for it, masked, when the variable is
  unset on an interactive console. No command-line option takes a token. It is read when the
  first request is made and never written, logged or returned.
- **Scripts.** `allow_connectors: ["python"]` or `["r"]` lets the evaluation run `Python.Execute`
  or `R.Execute` with the user's own interpreter (`BICRAFT_PYTHON_HOME`, `BICRAFT_R_HOME`, else
  the PATH; [formats/scripts.md](../formats/scripts.md)), for `model.refresh` and every command that
  takes `allow_connectors`. It is never inferred from the query (`query.folding`'s and
  `query.steps`' `connectors` never list it, so the editor never allows it unasked) and always
  refused in server mode. A command starts a script once; at its limit, or cancelled, it stops the
  script with the programs it started.
- **Snowflake.** `allow_connectors: ["snowflake"]` runs `Snowflake.Databases(server, warehouse
  [, [Role = …]])` through Snowflake's SQL API on `https://<account>.snowflakecomputing.com` only,
  with a programmatic access token `source.credentials {kind: "snowflake", server, token}` keeps
  for the account host, else from `BICRAFT_SNOWFLAKE_TOKEN` or the file
  `BICRAFT_SNOWFLAKE_TOKEN_FILE` names (the CLI also asks, masked), handled like the Databricks
  token; `source.navigate {kind: "snowflake" | "databricks"}` lists their tables and views (G58) ([formats/data-sources.md](../formats/data-sources.md), *Snowflake*).
- **PostgreSQL.** `allow_connectors: ["postgresql"]` runs `PostgreSQL.Database(server, database
  [, [Query = …]])` over the PostgreSQL protocol (TLS by default), with the user and password
  `source.credentials {kind: "postgresql"}` holds for the session or, without one,
  `BICRAFT_POSTGRESQL_USER` and `BICRAFT_POSTGRESQL_PASSWORD`; the password is never written,
  logged or returned ([formats/data-sources.md](../formats/data-sources.md), *PostgreSQL*).
- **MySQL.** `allow_connectors: ["mysql"]` runs `MySQL.Database(server, database [, [Query = …,
  ReturnSingleDatabase = …]])` over MySQL's client/server protocol (TLS by default), with the user
  and password `source.credentials {kind: "mysql"}` holds for the session or, without one,
  `BICRAFT_MYSQL_USER` and `BICRAFT_MYSQL_PASSWORD`; `source.navigate {kind: "mysql"}` lists its
  tables and views; the password is never written, logged or returned
  ([formats/mysql.md](../formats/mysql.md)).
- **Azure Database for PostgreSQL and for MySQL.** The same connectors run
  `AzurePostgreSQL.Database(server, database)` and `AzureDatabaseForMySQL.Database(server,
  database)` (with `allow_connectors: ["postgresql"]` and `["mysql"]`, the same credentials),
  over TLS only: an Azure server is refused before connecting when `BICRAFT_POSTGRESQL_ENCRYPT=0`
  or `BICRAFT_MYSQL_ENCRYPT=0` turned TLS off; `source.navigate {kind: "azure_postgresql" |
  "azure_mysql"}` lists their tables and views over those functions. Azure SQL, Synapse and SQL
  Managed Instance are `Sql.Database` (kind `sqlserver`). Tested against fake servers only
  ([formats/data-sources.md](../formats/data-sources.md), *Azure Database for PostgreSQL*).
- **Amazon Redshift.** The PostgreSQL connector also runs `AmazonRedshift.Database(server,
  database [, [Implementation = "2.0", BatchSize = …]])` (`allow_connectors: ["postgresql"]`, the
  same credentials), over TLS only, port 5439 by default, navigated by schema then table
  (`Name`), its folded queries in Redshift's SQL; `source.navigate {kind: "amazon_redshift"}`
  lists its tables and views. Tested against the fake PostgreSQL server only
  ([formats/data-sources.md](../formats/data-sources.md), *Amazon Redshift*).
- **SingleStore.** The MySQL connector also runs `SingleStoreODBC.Contents(server, database)`
  (`allow_connectors: ["mysql"]`, the same credentials; SingleStore speaks MySQL's protocol),
  navigated by `Name` and `Kind`; a DSN or connection string and any option are refused;
  `source.navigate {kind: "singlestore"}` lists the database's tables and views. Tested against
  the fake MySQL server only ([formats/mysql.md](../formats/mysql.md), *SingleStore*).
- **Azure HorizonDB.** The PostgreSQL connector also runs `AzureHorizonDB.Database(server,
  database [, [CommandTimeout = …]])` (`allow_connectors: ["postgresql"]`, the same credentials),
  over TLS only, navigated as `PostgreSQL.Database`; any other option is refused;
  `source.navigate {kind: "azure_horizondb"}` lists its tables and views. Tested against the fake
  PostgreSQL server only ([formats/data-sources.md](../formats/data-sources.md), *Azure HorizonDB*).
- **IBM Db2.** `allow_connectors: ["db2"]` runs `DB2.Database(server, database [, [Query = …,
  PackageCollection = …]])` over DRDA, always inside TLS (the server's TLS port, 50000 by
  default), with the user id and password `source.credentials {kind: "db2"}` holds for the
  session or, without one, `BICRAFT_DB2_USER` and `BICRAFT_DB2_PASSWORD`;
  `source.navigate {kind: "db2"}` lists its tables and views; the password is never written,
  logged or returned. Compared with a real Db2 11.5 for Linux; Db2 for z/OS and for i were not
  reached ([formats/db2.md](../formats/db2.md)).
- **MariaDB.** `allow_connectors: ["mariadb"]` runs `MariaDB.Contents(server[;database] [,
  database [, CreateNavigationProperties]])` over the MySQL connector's client (its TLS settings),
  with the user and password `source.credentials {kind: "mariadb"}` holds or, without one,
  `BICRAFT_MARIADB_USER` and `BICRAFT_MARIADB_PASSWORD`; `source.navigate {kind: "mariadb",
  server, database?}` lists every database's tables and views (`Name`/`Kind` steps) or one
  database's; folded queries and DirectQuery's grouped query are MySQL's. Compared with a real
  MariaDB 10.11 ([formats/mysql.md](../formats/mysql.md) *MariaDB*).
- **Vertica.** `allow_connectors: ["vertica"]` runs `Vertica.Database(server, database [,
  [ConnectionTimeout, CommandTimeout]])` over the PostgreSQL connector's client in its Vertica mode
  (its TLS settings; default port 5433), with the user and password `source.credentials {kind:
  "vertica"}` holds or, without one, `BICRAFT_VERTICA_USER` and `BICRAFT_VERTICA_PASSWORD`;
  `source.navigate {kind: "vertica", server, database}` lists each schema's tables and views
  (`Name`/`Kind` steps); folded queries and DirectQuery's grouped query are written in Vertica's
  SQL (sorts not folded); `Value.NativeQuery` is refused. Tested against the fake PostgreSQL
  server's Vertica mode only, never a real Vertica server ([formats/vertica.md](../formats/vertica.md)).
- **Data Virtuality LDW.** `allow_connectors: ["datavirtuality"]` runs
  `DataVirtuality.Database(server, database [, options])` over the PostgreSQL connector's client in
  its Data Virtuality mode (its TLS settings; default port 35433; the options record must be
  empty), with the user and password `source.credentials {kind: "datavirtuality"}` holds or,
  without one, `BICRAFT_DATAVIRTUALITY_USER` and `BICRAFT_DATAVIRTUALITY_PASSWORD`;
  `source.navigate {kind: "datavirtuality", server, database}` lists each schema's tables and
  views (`Name`/`Kind` steps); column picks, number, date and logical filters and row counts fold,
  text comparisons, sorts, groupings and joins run locally; `Value.NativeQuery` is refused. Tested
  against the fake PostgreSQL server only, never a real Data Virtuality server
  ([formats/data-virtuality.md](../formats/data-virtuality.md)).
- **ClickHouse.** `allow_connectors: ["clickhouse"]` runs `ClickHouse.Database(server, port [,
  database [, options]])` over ClickHouse's HTTP interface (HTTPS unless `SSLMode=disable` or
  `BICRAFT_CLICKHOUSE_ENCRYPT=0`; default port 8443), with the user and password
  `source.credentials {kind: "clickhouse"}` holds or, without one, `BICRAFT_CLICKHOUSE_USER` and
  `BICRAFT_CLICKHOUSE_PASSWORD`; `source.navigate {kind: "clickhouse", server, port?, database?}`
  lists every database's tables and views (`Name`/`Kind` steps) or one database's; folded queries
  and DirectQuery's grouped query are written in ClickHouse's SQL (a rounded product is refused);
  `Value.NativeQuery` is refused. Compared with a real ClickHouse 26.12; ClickHouse Cloud was
  not reached ([formats/clickhouse.md](../formats/clickhouse.md)).
- **Google BigQuery.** `allow_connectors: ["bigquery"]` runs `GoogleBigQuery.Database([options])`
  over BigQuery's REST API v2, with the access token `source.credentials {kind: "bigquery", token}`
  holds (one per session; `clear: true` drops it) or, without one, `BICRAFT_BIGQUERY_TOKEN`;
  `source.navigate {kind: "bigquery", project?, billing_project?}` lists every project's (or one
  project's) datasets, tables and views; queries run in the billing project (`BillingProject`, else
  the first project listed); folded queries and DirectQuery's grouped query are written in
  GoogleSQL; `Value.NativeQuery` is refused. Privacy levels and Data source settings name the
  source `GoogleBigQuery`. `BICRAFT_BIGQUERY_API_ROOT` replaces Google's API root, for tests and
  private endpoints. `GoogleBigQueryAad.Database(billingProject[, options])` (Microsoft Entra ID)
  runs over the same client: its Entra access token, from `source.credentials {kind: "bigquery",
  server: "GoogleBigQueryAad", token}` or the sign-in `source.sign_in {kind: "bigquery", scope}`,
  is exchanged for a Google token at Google's Security Token Service (`BICRAFT_BIGQUERY_STS_URL`
  replaces its URL for tests); `source.navigate {kind: "bigquery_entra", billing_project,
  audience?, project?}` lists the same items with that source; privacy levels name it
  `GoogleBigQueryAad`. Tested against a fake REST server and a fake STS only, never real BigQuery
  ([formats/bigquery.md](../formats/bigquery.md)).
- **Google Sheets.** `allow_connectors: ["googlesheets"]` runs `GoogleSheets.Contents(url)`: the
  spreadsheet (`https://docs.google.com/spreadsheets/d/<id>…`, other URLs refused) exported as a
  workbook through the Google Drive API v3 (at most 10 MB) and read as `Excel.Workbook` reads one,
  with the access token `source.credentials {kind: "googlesheets", token}` holds (one per session;
  `clear: true` drops it) or, without one, `BICRAFT_GOOGLE_SHEETS_TOKEN`; `source.navigate {kind:
  "googlesheets", url}` lists the sheets. Privacy levels and Data source settings name each
  spreadsheet by its URL (kind `googlesheets`). `BICRAFT_GOOGLE_SHEETS_API_ROOT` replaces Google's
  API root, for tests and private endpoints. Tested against a fake Drive API only, never a real
  Google account ([formats/google-sheets.md](../formats/google-sheets.md)).
- **Google Analytics.** `allow_connectors: ["googleanalytics"]` runs
  `GoogleAnalytics.Accounts([Implementation = "2.0"])` (Google Analytics 4; `"1.0"`, Universal
  Analytics, refused): the accounts and properties through Google's Analytics Admin API, and a
  property's report through the Analytics Data API, folded from `Cube.Transform`,
  `Cube.AddAndExpandDimensionColumn`, `Cube.AddMeasureColumn`, `Cube.CollapseAndRemoveColumns`
  and `Table.FirstN` (other cube functions refused), with the access token
  `source.credentials {kind: "googleanalytics", token}` holds (`analytics.readonly` scope; one per
  session; `clear: true` drops it) or, without one, `BICRAFT_GOOGLE_ANALYTICS_TOKEN`. An exhausted
  quota is a catchable `DataSource.Error`. Privacy levels and Data source settings name the one
  source `GoogleAnalytics`. `BICRAFT_GOOGLE_ANALYTICS_ADMIN_ROOT` and
  `BICRAFT_GOOGLE_ANALYTICS_DATA_ROOT` replace Google's API roots, for tests. Tested against a
  fake API only, never a real Google account
  ([formats/google-analytics.md](../formats/google-analytics.md)).
- **Smartsheet.** `allow_connectors: ["smartsheet"]` runs `SmartsheetGlobal.Contents(region)`
  (`"US"` or `"EU"`; the options record takes no field; `SmartsheetGlobal.Query` is refused, Learn
  documents no parameter for it): the workspaces, then `Sheets` and `Reports` folders, each sheet
  and report a table read page by page, its columns typed by their Smartsheet column type, with
  the API access token `source.credentials {kind: "smartsheet", token}` holds (one per session;
  `clear: true` drops it; Desktop's OAuth sign-in is not available) or, without one,
  `BICRAFT_SMARTSHEET_TOKEN`, sent to the region's API host only. The rate limit (HTTP 429) is
  retried, then a catchable `DataSource.Error`. Privacy levels and Data source settings name the
  one source `Smartsheet`. Tested against a fake API only, never a real Smartsheet account
  ([formats/smartsheet.md](../formats/smartsheet.md)).
- **SIS-CC SDMX.** `allow_connectors: ["sdmx"]` runs `SDMX.Contents(url, option [, language])`:
  one anonymous `GET` of the SDMX REST data query URL asking for SDMX-CSV with labels
  (`Accept-Language` from `language`, such as `"fr-CH, fr, en"`), read as one row per observation,
  `OBS_VALUE` a number column; `option` is `"Show codes and labels"`, `"Show codes only"` or
  `"Show labels only"`. Another format (SDMX-ML, SDMX-JSON) or a non-number value is an error. The
  privacy kind is `web`, the source the URL. `source.navigate {kind: "sdmx", url, option,
  language?}` answers the call as one item (named after the URL's dataflow id), read once; Get
  data's *SIS-CC SDMX* entry runs it. Tested against a fake SDMX service only ([formats/sdmx.md](../formats/sdmx.md)).
- **Salesforce.** `allow_connectors: ["salesforce"]` runs `Salesforce.Data([loginUrl, options])`
  (Salesforce Objects) and `Salesforce.Reports([loginUrl, options])` (Salesforce Reports) over
  Salesforce's REST API, with an OAuth access token: the one `source.credentials {kind:
  "salesforce", url?, token}` holds for the login URL (production's `https://login.salesforce.com`
  without `url`; `clear: true` drops it), else the org's sign-in (`source.sign_in {kind:
  "salesforce", url?, client_id, redirect_port?}`: the browser flow with PKCE and the consumer key
  of the user's connected app, or `BICRAFT_SALESFORCE_CLIENT_ID`; renewed), else
  `BICRAFT_SALESFORCE_TOKEN`; `source.navigate {kind: "salesforce", url?, reports?, api_version?}`
  lists the org's objects by API name, or with `reports: true` its reports by name. Objects fold
  their columns and first rows into SOQL; reports read the detail rows of tabular reports (at most
  2,000, Salesforce's limit); `CreateNavigationProperties=true` and other options not documented
  are refused. A login URL must be `https://` on `salesforce.com` or `cloudforce.com`. Tested
  against a fake server only, never a real org ([formats/salesforce.md](../formats/salesforce.md)).
- **Starburst (Trino).** `allow_connectors: ["starburst"]` runs `StarburstPresto.Contents(host,
  port [, options])` over Trino's HTTP client protocol (HTTPS unless `SSL=0` in
  `ExtraConnectionString` or `BICRAFT_STARBURST_ENCRYPT=0`; the Get data entry's default port 443),
  with the user and optional password `source.credentials {kind: "starburst"}` holds or, without
  one, `BICRAFT_STARBURST_USER` and `BICRAFT_STARBURST_PASSWORD` (a password is sent over HTTPS
  only); `source.navigate {kind: "starburst", server, port?, catalog?}` lists every catalog's
  schemas and tables (`Name`/`Kind` steps) or one catalog's; folded queries and DirectQuery's
  grouped query are written in Trino's SQL; `Value.NativeQuery` is refused. Compared with a
  real Trino 484; Starburst Enterprise was not reached ([formats/trino.md](../formats/trino.md)).
- **Azure Data Explorer.** `allow_connectors: ["kusto"]` runs `AzureDataExplorer.Contents(cluster
  [, database [, tableOrQuery [, options]]])`, `AzureDataExplorer.Databases(cluster [, options])`
  and the older `Kusto.*` names over the Kusto REST API (HTTPS unless `BICRAFT_KUSTO_ENCRYPT=0`),
  with a Microsoft Entra access token: the one `source.credentials {kind: "kusto", server, token}`
  holds (used as given, never renewed), else the cluster's sign-in, which BIcraft runs itself
  (`source.sign_in {kind: "kusto", server}`, scope `https://<cluster host>/.default`, renewed),
  else `BICRAFT_KUSTO_TOKEN`; `source.navigate {kind: "kusto", server, database?}` lists every
  database's tables or one database's (`Name` steps); folded queries and DirectQuery's grouped query
  are written in KQL; a query argument runs as given; `Value.NativeQuery` and
  `AzureDataExplorer.KqlDatabase` are refused. Tested against a fake REST server only, never a real
  cluster ([formats/kusto.md](../formats/kusto.md)).
- **Analysis Services.** `allow_connectors: ["analysisservices"]` runs
  `AnalysisServices.Database(server, database, [Query = "…"])` (a DAX or MDX statement's rowset)
  and `AnalysisServices.Databases(server)` over XML for Analysis, to the URL of `msmdpump.dll`
  (`https://<server>/olap/msmdpump.dll`); `asazure://`, `powerbi://` and bare server names, and a
  database without `Query` (its cubes), are refused with the reason. The credential is the one
  `source.credentials {kind: "analysisservices", server, authentication?: basic | token | anonymous,
  user?, password?, token?}` holds (HTTPS only), else the endpoint's sign-in (`source.sign_in {kind:
  "analysisservices", server}`), else `BICRAFT_ANALYSISSERVICES_USER` and `_PASSWORD`, else
  `BICRAFT_ANALYSISSERVICES_TOKEN`. `source.navigate {kind: "analysisservices", server,
  database?}` lists the cubes and perspectives (and `{kind: "atscale", server}` an AtScale
  endpoint's), each with its `view`; the same command with `view: {database, cube, view?}` lists
  that view's dimensions, hierarchies, levels and measures (by display folder), and with `fields`
  (unique names of levels and measures) answers the view's `Cube.Transform` query, loadable.
  Tested against a fake endpoint only, never a real server
  ([formats/xmla.md](../formats/xmla.md)).
- **Dataverse.** `allow_connectors: ["sqlserver"]` also runs `CommonDataService.Database(server [,
  [CreateNavigationProperties]])` over the environment's TDS endpoint, signed in with Microsoft
  Entra ID only (`source.sign_in {kind: "sqlserver", server}`, scope `https://<environment
  host>/.default`; a login is refused before connecting); `source.navigate {kind: "dataverse",
  server}` lists the environment's tables (schema `dbo`, by logical name); `Value.NativeQuery`
  runs a `SELECT` in Dataverse's read-only SQL and refuses writes and the other statements Learn
  lists as unsupported before sending them. Tested against the fake TDS server only, never a real
  environment ([formats/tds.md](../formats/tds.md), *Dataverse*).
- **Azure Blob Storage, Data Lake Storage Gen2, Table Storage and HDInsight (HDFS).** `allow_connectors: ["azurestorage"]` runs
  `AzureStorage.Blobs(account [, options])` (the containers, `Name` and `Data`; each container's
  blobs a files table), `AzureStorage.DataLake(url [, options])` (the files under a Data Lake
  folder, flat or with `HierarchicalNavigation = true`), `AzureStorage.BlobContents(url)` and
  `AzureStorage.DataLakeContents(url)` over the Storage REST API (HTTPS unless
  `BICRAFT_AZURE_STORAGE_ENCRYPT=0`). Requests are signed with the account key that
  `source.credentials {kind: "azurestorage", account, key}` holds (Shared Key), or carry a Microsoft
  Entra token (`authentication: "token"`, or `source.sign_in {kind: "azurestorage", account}`,
  scope `https://storage.azure.com/.default`, renewed), carry a shared access signature in their
  query string (`authentication: "sas", token`, over HTTPS or to a loopback address only), or
  nothing (`authentication: "anonymous"`); without one, `BICRAFT_AZURE_STORAGE_KEY`, then `BICRAFT_AZURE_STORAGE_TOKEN`.
  `source.navigate {kind: "azurestorage", account}` lists the containers (each its files' loadable
  columns); with `container`, or `{kind: "azurestorage", url}` for a Data Lake folder, it lists the
  files as a folder's: the file list and its CSV files appended (Get data's Azure Blob Storage and
  Azure Data Lake Storage Gen2 entries). A file's `Content` is read
  when used, so `Csv.Document`, `Excel.Workbook` and the other file functions combine blobs.
  `AzureStorage.Tables(account [, [Timeout]])` (Azure Table Storage, the account key or a token
  only) gives the tables (`Name`, `Data`), each table's entities as `PartitionKey`, `RowKey`,
  `Timestamp` and a `Content` record of the other properties; `source.navigate {kind:
  "azurestorage", account, service: "table"}` lists them. `HdInsight.Containers(account)`,
  `HdInsight.Contents(account)` and `HdInsight.Files(account, container)` (Azure HDInsight
  (HDFS), the account key or anonymous access) list a cluster's storage account as
  `AzureStorage.Blobs` does (`service: "hdinsight"`).
  Tested against a fake storage server only, never a real account
  ([formats/azure-storage.md](../formats/azure-storage.md)).
- **Azure Cosmos DB.** `allow_connectors: ["cosmosdb"]` runs `DocumentDB.Contents(url [, database,
  collection])` (Desktop's Azure Cosmos DB v1 connector) over the REST API of the SQL API (HTTPS
  unless `BICRAFT_COSMOSDB_ENCRYPT=0`): the databases (`id`, `Collections`), a database's
  collections (`db_id`, `id`, `Documents`), a collection's documents (`Document`, one record each,
  arrays as lists), paged by continuation. Requests are signed with the account key that
  `source.credentials {kind: "cosmosdb", url, key}` holds (master-key token), else
  `BICRAFT_COSMOSDB_KEY`; options are refused (Learn documents none). `source.navigate {kind:
  "cosmosdb", url, database?}` lists the collections, each `m`
  `DocumentDB.Contents(url, database, collection)`. Tested against a fake server only, never a
  real account; the column names are not compared with Desktop
  ([formats/cosmosdb.md](../formats/cosmosdb.md)).
- **Azure Resource Graph.** `allow_connectors: ["resourcegraph"]` runs
  `AzureResourceGraph.Query(query [, scope, subscription, managementGroup, options])` over
  Resource Graph's REST API on Azure Resource Manager (HTTPS unless
  `BICRAFT_RESOURCE_GRAPH_ENCRYPT=0`): the scope `Tenant`, `Subscription` or `Management group`
  with comma-separated ids, `[resultTruncated = false]` for every page (else the first 1000
  records), the columns typed from the answer. Requests carry the token of `source.sign_in
  {kind: "resourcegraph"}` or `source.credentials {kind: "resourcegraph", token}`, else
  `BICRAFT_RESOURCE_GRAPH_TOKEN`; other options are refused. `source.navigate {kind:
  "resourcegraph", query, scope?, subscriptions?, management_groups?, result_truncated?}` runs
  the query once and gives one item whose `m` is the call. Tested against a fake server only,
  never a real tenant ([formats/resource-graph.md](../formats/resource-graph.md)).
- **Azure Cost Management.** `allow_connectors: ["costmanagement"]` runs
  `AzureCostManagement.Tables(scope, scopeValue, numberOfMonths [, [startDate, endDate]])` over
  the Microsoft.Consumption REST API on Azure Resource Manager, with the Resource Graph token
  (`source.sign_in` or `source.credentials {kind: "resourcegraph"}`) and settings: the scope
  `Enrollment Number` or `Manually Input Scope` (a billing account or billing profile path),
  the Navigator's tables by the scope's level, each read across its `nextLink` pages with the
  date range where the call takes one. `source.navigate {kind: "costmanagement", scope,
  scope_value, months, start_date?, end_date?}` lists the tables (`name`, `key`, `columns`, `m`)
  without reading them. Usage details, Price sheets and RI charges are not read. Tested against a fake
  server only, never a real billing account
  ([formats/cost-management.md](../formats/cost-management.md)).
- **Azure Synapse Analytics workspace.** `allow_connectors: ["synapse"]` runs
  `Synapse.Contents(option?)` (no option field): the workspaces Azure Resource Manager lists in
  every subscription, a workspace's SQL pools (`Built-in`, the serverless one, then the dedicated
  pools with their `Status`; one that is not `Online` is named as such), a pool's databases, then
  a database's tables read and folded as `Sql.Database` does. The listings send the Resource Graph
  token (`source.sign_in` or `source.credentials {kind: "resourcegraph"}`), the pools the SQL
  Server sign-in of the endpoint or of `sql.azuresynapse.net`. `source.navigate {kind:
  "synapse_workspace", workspace?, pool?, database?}` lists one level: the workspaces, a
  workspace's pools, the `Built-in` pool's databases (each with the `navigate` parameters that
  open it; a paused pool with an `error` instead), or a database's tables with their `m`.
  Tested against fake servers only, never a real tenant
  ([formats/synapse-workspace.md](../formats/synapse-workspace.md)).
- **Active Directory.** `allow_connectors: ["activedirectory"]` runs
  `ActiveDirectory.Domains(forestRootDomainName)` over LDAP v3, LDAPS by default
  (`BICRAFT_ACTIVEDIRECTORY_SECURITY=starttls` for StartTLS): the forest's domains (`Name`,
  `Data`, `Kind`), each domain's object categories, each category's objects
  (`distinguishedName`, `objectClass`, an `Attributes` record). It signs in with a simple bind of
  the user name and password of `source.credentials {kind: "activedirectory", domain, user,
  password}`, else `BICRAFT_ACTIVEDIRECTORY_USER` / `_PASSWORD`, sent only over TLS; Windows
  sign-in as the current user is refused. `source.navigate {kind: "activedirectory", domain}`
  lists `domain.category` items. Tested against a fake server only, never a real domain; the
  shape is BIcraft's own ([formats/active-directory.md](../formats/active-directory.md)).
- **Amazon S3.** `allow_connectors: ["amazons3"]` runs `AmazonS3.Storage([url, roleArn, options])`
  over S3's REST API (HTTPS unless `BICRAFT_AMAZON_S3_ENCRYPT=0`), each request signed with AWS
  Signature Version 4 (`crates/sigv4`): without a URL, the access key's buckets (`Name`, `Data`, each
  reached in its own region); with a bucket or folder URL (virtual-hosted or path style, the region
  read from the host), one folder level, its folders first (`Content`, `Name`, `Extension`, the
  dates, `Attributes`, `Folder Path`), paged by continuation tokens, a file's bytes read when its
  `Content` is used. The key is the one `source.credentials {kind: "amazons3", url?,
  access_key_id, secret_access_key, session_token?}` holds, else `BICRAFT_AMAZON_S3_ACCESS_KEY_ID`,
  `BICRAFT_AMAZON_S3_SECRET_ACCESS_KEY` and `BICRAFT_AMAZON_S3_SESSION_TOKEN`; `roleArn`
  (Microsoft Entra ID) and options are refused. `source.navigate {kind: "amazons3", url?}` lists the
  buckets, or gives the folder as one item whose `m` is the call. Tested against a fake server
  only, never a real bucket; the folder shape is not compared with Power BI
  ([formats/amazon-s3.md](../formats/amazon-s3.md)).
- **Amazon Athena.** `allow_connectors: ["amazonathena"]` runs `AmazonAthena.Databases(DSN, role
  [, options])` over Athena's public API (HTTPS unless `BICRAFT_AMAZON_ATHENA_ENCRYPT=0`), each
  request signed with AWS Signature Version 4. The DSN's settings come from the registry's
  `ODBC.INI` keys on Windows or `odbc.ini` files elsewhere (`BICRAFT_AMAZON_ATHENA_ODBC_INI`
  names one file instead); no ODBC driver is loaded. It lists catalogs, databases, then tables and
  views, and reads a table with a `SELECT` (its columns, filters, sorts and row limit folded)
  started, polled and read page by page. The key is the one `source.credentials {kind:
  "amazonathena", dsn, access_key_id, secret_access_key, session_token?}` holds, else
  `BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID`, `BICRAFT_AMAZON_ATHENA_SECRET_ACCESS_KEY` and
  `BICRAFT_AMAZON_ATHENA_SESSION_TOKEN`, else the DSN's own (`AuthenticationType=IAM
  Credentials`); `role` (Microsoft Entra ID) and options are refused. `source.navigate {kind:
  "amazonathena", dsn}` lists the tables. Tested against a fake server only, never real Athena
  ([formats/amazon-athena.md](../formats/amazon-athena.md)).
- **Delta Sharing.** `allow_connectors: ["deltasharing"]` runs `DeltaSharing.Contents(host,
  [rowLimitHint])` over the open Delta Sharing REST protocol (HTTPS unless
  `BICRAFT_DELTA_SHARING_ENCRYPT=0`): the server's shares, then schemas, then tables (kinds
  `Share`, `Schema`, `Table`), each listing paged; a table is read by its query (`limitHint`, the
  row limit, 1,000,000 by default) and the pre-signed Parquet files it names, fetched without the
  token, partition values added as columns. The bearer token is the one
  `source.credentials {kind: "deltasharing", url, token}` holds, else
  `BICRAFT_DELTA_SHARING_TOKEN`, else the profile file `BICRAFT_DELTA_SHARING_PROFILE` names when
  its endpoint is the host; OIDC, the change data feed, deletion vectors and Delta-format answers,
  predicate hints and other options are refused by name. `source.navigate {kind: "deltasharing",
  url, share?}` gives the tables, each with its `m`. Tested against a fake server only, never a
  real sharing server; the navigation kinds are not compared with Power BI
  ([formats/delta-sharing.md](../formats/delta-sharing.md)).
- **OpenSearch Project and Amazon OpenSearch Service.** `allow_connectors: ["opensearch"]` runs
  `OpenSearchProject.Contents(Server, Port, UseSSL)` and `AmazonOpenSearchService.Contents(Server,
  Port, UseSSL)` over the SQL plugin's REST API (`POST /_plugins/_sql`, JDBC answers read page by
  page with the cursor): the indexes (`Name`, `Data`, `Kind` `"Table"`), each index's columns
  from `DESCRIBE TABLES`, types BIcraft does not read refused by name; only null tests and the
  row count fold. Sign-in is the one `source.credentials {kind: "opensearch", server,
  authentication?: "anonymous" | "basic" | "aws_sigv4", user?, password?, access_key_id?,
  secret_access_key?, session_token?, region?}` holds for the host, else
  `BICRAFT_OPENSEARCH_USER` / `_PASSWORD` (Basic) or `BICRAFT_OPENSEARCH_ACCESS_KEY_ID` /
  `_SECRET_ACCESS_KEY` / `_SESSION_TOKEN` / `_REGION` (AWS Signature Version 4, service `es`),
  else anonymous; a password or key is never sent over plain HTTP. `source.navigate {kind:
  "opensearch" | "amazon_opensearch", server, port?, use_ssl?}` lists the indexes. Tested against
  a fake cluster only, never a real one ([formats/opensearch.md](../formats/opensearch.md)).
- **FHIR.** `allow_connectors: ["fhir"]` runs `Fhir.Contents(url, searchQuery)` over the HL7 FHIR
  R4 RESTful API (HTTPS unless `BICRAFT_FHIR_ENCRYPT=0`): the resource types the server's
  CapabilityStatement says it searches (`Name`, `Data`, `Kind` `"Table"`), or the type of the
  search query (`"Patient?gender=female"`, relative to the URL); a type's table reads every page of
  its search through the Bundles' `next` links (on the server's URL only), each resource a row,
  its top-level elements as columns (records, lists, arrays of elements as nested tables) and
  `<referenceId>`. Sign-in is the organizational account's access token `source.credentials
  {kind: "fhir", url, authentication?: "organizational" | "anonymous", token?}` holds for the
  server, else anonymous; other kinds are refused by name. `source.navigate {kind: "fhir", url,
  search_query?}` lists the types, each with its `m`. Nothing folds into the search. Tested
  against a fake server only, never a real one ([formats/fhir.md](../formats/fhir.md)).
- **Elasticsearch.** `allow_connectors: ["elasticsearch"]` runs `ElasticSearch.Database(url)`
  over Elasticsearch's SQL REST API (`POST /_sql?format=json`, read page by page with the cursor,
  closed with `POST /_sql/close` when a read stops early): the indexes (`Name`, `Data`, `Kind`
  `"Table"`), each index's columns from `SHOW COLUMNS`, `nested` and other types BIcraft does not
  read refused by name; a non-empty `keyColumnName` is refused. Sign-in is the one
  `source.credentials {kind: "elasticsearch", url, authentication?: "anonymous" | "basic", user?,
  password?}` holds for the URL's host, else `BICRAFT_ELASTICSEARCH_USER` / `_PASSWORD`, else
  anonymous; a password is never sent over plain HTTP. `source.navigate {kind: "elasticsearch",
  url}` lists the indexes. Tested against a fake cluster only
  ([formats/opensearch.md](../formats/opensearch.md#elasticsearch)).
- **Common Data Service (legacy) and Business Central.** `allow_connectors: ["odata"]` also runs
  `Cds.Entities(url [, options])` (a Dataverse environment's Web API) and
  `Dynamics365BusinessCentral.ApiContentsWithOptions(environment, company, apiRoute [, options])`
  over the OData client, with a Microsoft Entra sign-in only (`source.sign_in {kind: "odata",
  url}`: the environment's URL, or `https://api.businesscentral.dynamics.com/`; any other
  credential is refused before a request); `source.navigate {kind: "dataverse_legacy", url}` lists
  the entity sets, `{kind: "business_central", environment, company?}` each company's standard API
  entity sets. `DynamicsNav.Contents(url, company)` (Dynamics NAV and Business Central on premises)
  reads a server instance's OData web services with a Basic credential only (`source.credentials
  {kind: "web", url, authentication: "basic", user, password}`: a user name and a password or web
  service access key); `source.navigate {kind: "dynamics_nav", url, company}` lists the company's
  web services. Tested against fake OData services only ([formats/dynamics.md](../formats/dynamics.md)).
- **Intune Data Warehouse (v2).** `allow_connectors: ["odata"]` also runs
  `IntuneV2.Contents(dataWarehouseAsuUri [, [maxHistoryDays = n]])` over the OData client: the
  feed URL's query options (`api-version`, added as `v1.0` when absent) and `maxhistorydays` go
  with every request, `$metadata` included; Microsoft Entra ID only (`source.sign_in {kind:
  "odata", url}`, whose default scope for a `*.manage.microsoft.com` URL is
  `https://api.manage.microsoft.com/.default`, or a pasted token through `source.credentials
  {kind: "web", url, authentication: "bearer", token}`); `source.navigate {kind: "intune", url,
  max_history_days?}` lists the entity collections. Tested against a fake warehouse only
  ([formats/intune.md](../formats/intune.md)).
- **Cognite Data Fusion (OData).** `allow_connectors: ["odata"]` also runs
  `Cognite.Contents(project [, environment])` over the OData client: a project name is read at
  `<environment>/odata/<version>/projects/<project>` (`environment` default
  `https://api.cognitedata.com`, one path segment after it the API version, else `v1`), a data
  model URL as given; custom queries refused; Microsoft Entra ID only (`source.sign_in {kind:
  "odata", url}` or a pasted token); `source.navigate {kind: "cognite", project, environment?}`
  lists the entity sets. Tested against a fake CDF service only
  ([formats/cognite.md](../formats/cognite.md)).
- **Power BI datamarts.** `allow_connectors: ["sqlserver"]` also runs `PowerBI.Datamarts(server)`
  over the TDS client, a Microsoft Entra token only (`source.sign_in {kind: "sqlserver",
  server}`): the endpoint's databases, then their tables; `source.navigate {kind: "datamarts",
  server}` lists every database's tables with their queries. Tested against the fake TDS server
  only ([formats/fabric.md](../formats/fabric.md#power-bi-datamarts)).
- **Microsoft Outlook Calendar.** `allow_connectors: ["odata"]` also runs
  `MicrosoftGraphCalendar.Contents([HierarchicalNavigation, ColumnView])` over the OData
  connector's client against Microsoft Graph: the calendars, then each one's events (or, with
  `HierarchicalNavigation = false`, the user's events as one table), pages followed through
  `@odata.nextLink`, a 429 or 503 retried after its `Retry-After` within bounds; Microsoft Entra ID
  only (`source.sign_in {kind: "odata", url: "https://graph.microsoft.com/"}`, or a pasted token
  through `source.credentials {kind: "web", url: "https://graph.microsoft.com/", authentication:
  "bearer", token}`); `source.navigate {kind: "outlook_calendar", hierarchical?, column_view?}`
  lists the calendars. Tested against a fake Graph only ([formats/outlook.md](../formats/outlook.md)).
- **IBM Informix.** `allow_connectors: ["informix"]` runs `Informix.Database(server, database [,
  [Query = …]])` over the Db2 connector's DRDA client, inside TLS on the server's DRDA port (the
  server text must name it), with the user id and password `source.credentials {kind:
  "informix"}` holds or, without one, `BICRAFT_INFORMIX_USER` and `BICRAFT_INFORMIX_PASSWORD`;
  `source.navigate {kind: "informix"}` lists the tables and views of `systables`; folded queries
  and DirectQuery's grouped query are written in Informix's SQL. Tested against the fake DRDA
  server's Informix mode only, never a real Informix server
  ([formats/db2.md](../formats/db2.md) *IBM Informix*).
- **SAP HANA.** `allow_connectors: ["saphana"]` runs `SapHana.Database(server [, [Query = …,
  CommandTimeout = …, ConnectionTimeout = …]])` over SAP HANA's SQL Command Network Protocol,
  inside TLS (port 30015 by default; never without TLS for a `*.hanacloud.ondemand.com` host),
  signing in with SCRAM and the user and password `source.credentials {kind: "saphana"}` holds
  for the session or, without one, `BICRAFT_SAPHANA_USER` and `BICRAFT_SAPHANA_PASSWORD`;
  `source.navigate {kind: "saphana"}` (a server, no database) lists its tables and views by
  schema; the password is never written, logged or returned. Tested against a fake server only,
  never a real SAP HANA server ([formats/hana.md](../formats/hana.md)).
- **Exasol.** `allow_connectors: ["exasol"]` runs `Exasol.Database(server, encrypted)` over
  Exasol's JSON API on a WebSocket (port 8563 by default; TLS when `encrypted` is `"Yes"`, a
  `host/FINGERPRINT` pinning the certificate), signing in with the user and password
  `source.credentials {kind: "exasol"}` holds for the session or, without one,
  `BICRAFT_EXASOL_USER` and `BICRAFT_EXASOL_PASSWORD` (the password encrypted with the server's
  RSA key); `source.navigate {kind: "exasol", server, encrypted?: bool}` (default `true`) lists
  the schemas, then each schema's tables and views; the password is never written, logged or
  returned. Tested against a fake server only, never a real Exasol server
  ([formats/exasol.md](../formats/exasol.md)).
- **IBM Netezza.** `allow_connectors: ["netezza"]` runs `Netezza.Database(server, database
  [, options])` over Netezza's own protocol (port 5480 by default; TLS unless
  `BICRAFT_POSTGRESQL_ENCRYPT=0`), signing in with the user and password
  `source.credentials {kind: "netezza"}` holds for the session or, without one,
  `BICRAFT_NETEZZA_USER` and `BICRAFT_NETEZZA_PASSWORD` (MD5 or SHA-256);
  `source.navigate {kind: "netezza", server, database}` lists the tables and views, flat; the
  password is never written, logged or returned. Tested against a fake server only, never a
  real Netezza server ([formats/netezza.md](../formats/netezza.md)).
- **Oracle Database.** `allow_connectors: ["oracle"]` runs `Oracle.Database(server [, options])`
  over Oracle Net (port 1521 by default; TLS for a `tcps://` server; Easy Connect names only),
  signing in with O5LOGON and the user and password `source.credentials {kind: "oracle"}` holds
  for the session or, without one, `BICRAFT_ORACLE_USER` and `BICRAFT_ORACLE_PASSWORD`;
  `source.navigate {kind: "oracle", server}` (no database) lists the tables and views outside
  Oracle-maintained schemas; the password is never written, logged or returned. Tested against a
  fake server only, never a real Oracle server ([formats/oracle.md](../formats/oracle.md)).
- **Spark and Impala.** `allow_connectors: ["spark"]` runs `ApacheSpark.Tables(server, protocol
  [, options])` and `["impala"]` runs `Impala.Database(server [, options])` over HiveServer2's
  Thrift protocol: on TCP inside TLS with SASL `PLAIN` (Spark port 10000, Impala 21050), or for
  `SparkProtocol.HTTP` (2; `SparkProtocol.Standard` is 0) over HTTPS with basic authentication;
  the user and password come from `source.credentials {kind: "spark" | "impala"}` for the
  session (Impala also `authentication: "anonymous"`) or, without one, `BICRAFT_SPARK_USER` /
  `_PASSWORD` and `BICRAFT_IMPALA_USER` / `_PASSWORD`. `source.navigate {kind: "spark", server,
  protocol?: "standard" | "http"}` lists every table as `schema.table`, `{kind: "impala",
  server}` each database's tables as `database.table`; the password is never written, logged or
  returned. Tested against a fake HiveServer2 server only, never a real cluster
  ([formats/hiveserver2.md](../formats/hiveserver2.md)).
- **Hive LLAP.** `allow_connectors: ["hivellap"]` runs `ApacheHiveLLAP.Database(server, database,
  thriftTransport [, options])` (`HiveProtocol.Standard`, 1: TCP with SASL `PLAIN` inside TLS, port
  10500; `HiveProtocol.HTTP`, 2: HTTPS with
  basic authentication, port 10501) and `["azurehivellap"]` runs `AzureHiveLLAP.Database(server,
  database [, options])` (an HDInsight cluster over HTTPS, port 443, path `/hive2`), with the
  user and password of `source.credentials {kind: "hivellap" | "azurehivellap"}` or, without
  one, `BICRAFT_HIVELLAP_USER` / `_PASSWORD` and `BICRAFT_AZUREHIVELLAP_USER` / `_PASSWORD`.
  `source.navigate {kind: "hivellap", server, database, protocol?: "standard" | "http"}` and
  `{kind: "azurehivellap", server, database}` list the database's tables and views. Tested
  against a fake HiveServer2 server only ([formats/hiveserver2.md](../formats/hiveserver2.md)).
- Calculated tables and columns are then evaluated by BIcraft's DAX evaluator (PBIP:
  `not_computed` lists the ones it cannot evaluate; PBIX: nothing is written then).
- **A failing query.** Nothing is refreshed, and the error names every import table that failed,
  one per table (`nothing was refreshed (every import table must load): table 'X': …`). When a
  table's M raises an error, its message is followed by where the error starts, as lines of text
  (*M error context* below): the step, for an error value its row, column and the value read
  there, the step's M and a suggested fix. A refresh, of a PBIP project or a PBIX, reads 10 000
  rows of each step within 15 s to find it, so a refresh whose tables all load pays nothing. A
  failure that is not an M error (a query reading files without a `data_root`, a connector not
  allowed) keeps its message and hint. The command framework carries no structured error, so the
  context comes as text there.
- **Where the rows go (PBIP).** `<Name>.SemanticModel/.pbi/bicraft-data.bin`, BIcraft's own format,
  written only when every import table loads (atomically, and on the disk before it replaces the
  last one). Once a source refuses the credentials or does not answer, the tables not started yet
  are not asked for; the error names them. A refresh whose caller goes stops and writes nothing
  (both on a PBIX too). `INFO.PARTITIONS()` gives each table the time its rows were read. `.pbi/cache.abf` is never
  written or copied (its metadata is read, to know which tables' rows are the newest). A `.gitignore` that covers it is there first (`**/.pbi/bicraft-data.bin`,
  added when missing, which the result says): the file holds the source's rows.
- **Who reads them.** `dax.evaluate`, `report.render` and the viewer show, for each table, the newest rows its
  present query gave: those of this file or of the project's `cache.abf`, whichever is newer; a renamed table or column
  keeps its rows. A table whose query changed since is read from its query when it can run here, else from
  `cache.abf`'s older rows, named in `older_rows` and `warnings` until a refresh. With an explicit `cache_abf`,
  this file is not read.
- **Result.** `{path, refreshed_at, bytes, tables: [{table, origin: "m"|"dax", rows, columns, ms,
  statements: [{host, sql, rows, ms}], reused, policy?}], kept, reused, new_tables, parallel_loads,
  written, skipped, not_computed: [{table, column, reason}], connectors, elapsed_ms, warnings, schema?,
  source_relationships?}`.

### On a PBIX

The new rows are written into the file's `DataModel`, as Power BI Desktop's Refresh writes them,
so Desktop (and every other reader) opens the file with the new data:

- **What is refreshed.** Without `tables`: every import table (`m` partitions, import mode) and
  every calculated table. With `tables`: those (Desktop's "Refresh data" on a table), plus what
  reads them, found through the model's DAX dependencies and the relationships filters go through: calculated tables that read them are
  evaluated again (`origin: "dax"`), and a table whose calculated columns read them keeps its
  stored rows and gets those columns recomputed (`origin: "stored"`; its source is not run). A
  calculated column that reads refreshed data in a table BIcraft cannot refresh (DirectQuery) is listed in `stale`. Every other table keeps its storage files byte for byte;
  the relationships that touch a refreshed table get new indexes (dual tables are refreshed as
  import ones). DirectQuery
  and other partition kinds are `skipped` with the reason.
- **What is written.** The structural writer replaces each refreshed table (VertiPaq encoding,
  `H$`/`R$` system tables, the same name, lineage tags, measures, hierarchies, relationships,
  roles and perspectives); its partitions get `State` 1 (Ready) and `RefreshedTime` =
  `ModifiedTime` = the refresh time, and `LASTCUBEDATACHANGE` is raised to it, as Desktop does
  ([formats/metadata-sqlitedb.md](../formats/metadata-sqlitedb.md), *Refresh state*). The model's
  definition is unchanged.
- **Never a corrupt file.** Nothing is written unless every table loads and every relationship
  still holds (a "one" side with a duplicate or a blank is refused, as Desktop refuses it). The
  package goes to a `<name>.bicraft-tmp` sibling, is reopened with BIcraft's reader (the model's
  structure compared with the refreshed one, every refreshed table's row count checked), then
  renamed over the file; any error removes the temporary file and leaves the file as it was.
  `backup: true` (`--backup`) keeps the previous file as `<name>.bak`.
- **Unsaved edits.** Refused while the model has unsaved edits; `force: true` refreshes the file's
  saved model and keeps the edits unsaved (a later `file.save` writes them over the refreshed
  file). Data load options changed by `model.set` (relationship options, `parallel_loading`) and
  nothing else are not refused: the refresh applies them, as Desktop applies them at the next
  refresh, says so in `warnings`, and leaves them unsaved until `file.save` writes them. A PBIT
  holds no data and a thin report has no `DataModel`: both are refused.
- **Who may.** An editor (a read-only role is refused, as for any edit); in server mode the file
  is the workspace's and the per-file check of `file.save` applies: a refresh over a file another
  session saved or refreshed since this one read it is refused with `file_conflict`, and a
  refresh is a new revision of the file for the other sessions ("Document views").
- **Parallel loading.** The import tables load up to the model's `maxParallelismPerRefresh` at
  once (`model.set {parallel_loading}`, as for a project; one at a time while a connector logs its
  statements), `parallel_loads` in the result; their results and errors keep the model's order,
  so the file written is the one a serial refresh writes, byte for byte, and a panic while a table
  loads is that table's error.
- **Relationships on load.** `relationship_import` and `relationship_refresh` (the file's `Settings`
  part, as opened or changed by `model.set`) apply as on a project. A PBIX lists no earlier
  loads, so the tables loaded for the first time (`new_tables`) are those the file held no rows
  for (written without rows with `empty_tables`, or never loaded). The relationships imported, moved or deleted are
  written into the file with the rows (a table written again stores its key column as a
  relationship needs), so they leave nothing to save; one whose two tables are not both refreshed is
  passed over with why. They are recorded in the model's `BIcraft_SourceRelationships`
  annotation, so a later refresh updates or deletes only them (`source_relationships`).
  A refresh autodetects no relationship (as Desktop 2.160.1233.0's refresh, G106).
- **Memory.** The stored part is read where it is, block by block (up to 8 GB decompressed), never held whole. What
  that reading takes, each table's rows as they load, the new files and the new part are reserved against the process'
  memory limit (`BICRAFT_MEMORY_LIMIT`, [memory-and-files.md](../dev/memory-and-files.md#writing-large-tables)): what does not fit is refused before
  anything is written. Large new files wait in a temporary file (`BICRAFT_SPILL_DIR`, else the system's temporary folder). Tables
  loading at once reserve in one shared budget, under a lock, so the total stays within the
  limit; a table that would exceed it fails alone with its reason while the others still load. The
  other tables' data is never decoded. A CSV source is read region by region and each column
  kept coded (its distinct values and a 4-byte code a row) until it is encoded, not as one value
  per cell; at most 1,999,999,997 rows per table (the format's limit, one distinct row number a
  row).
- **Result.** `{path, format: "pbix", refreshed_at, tables: [{table, origin: "m"|"dax"|"stored",
  rows, columns, partitions, ms}], kept, reused, new_tables, parallel_loads, skipped: [{table, reason}],
  stale: [{table, column, reason}], connectors, statements, bytes, previous_bytes, backup,
  verified, phases_ms: {load, encode, write_verify}, elapsed_ms, warnings,
  source_relationships?}`. The app shows it in the answer window: a line
  (tables refreshed, kept, time) and the per-table grid, with a spinner while it runs.

```bash
bicraft-cli refresh Sales.pbix --data-root ./data             # every table
bicraft-cli refresh Sales.pbix --data-root ./data --table Product  # one table and what reads it
```

```bash needs-database
export BICRAFT_DATABRICKS_TOKEN=…   # set by the user, never in a file
bicraft-cli refresh projects/perso/perso.pbip --allow-connector databricks
bicraft-cli dax-query projects/perso/perso.pbip "EVALUATE ROW(\"Dépenses\", [Dépenses])"
```

Details: [formats/data-sources.md](../formats/data-sources.md), *Connectors* and *Refresh by
BIcraft*.

## Running DAX queries

`dax.evaluate {query, max_rows?, timeout_ms?, as_of?, utc_offset_minutes?, allow_cache_abf?, cache_abf?,
detail?}` (MCP `evaluate_dax_query`, CLI `bicraft-cli dax-query PATH (QUERY | --file QUERY.dax)
[--max-rows N] [--timeout-ms N] [--no-cache-abf] [--cache-abf CACHE.abf] [--as-of DATE] [--detail]`) runs
a DAX query over the open file's data with bicraft's own evaluator (the one behind the viewer and
calculated tables; no Power BI Desktop, also on Linux). Read-only.

- **Data**: a PBIX's `DataModel`; for a PBIP, for each table, the newest rows its present query gave, in BIcraft's
  data snapshot (`model.refresh`) or its `.pbi/cache.abf` (an explicit `cache_abf` wins over both); otherwise each table's partitions (M
  queries in BIcraft's Power Query evaluator, files only under `data_root`) and its calculated tables computed over them (at most 2,000,000 rows
  each; a refresh stores them).
  `allow_cache_abf` (default `true`) lets a caller whose rules forbid reading `cache.abf` refuse
  it: with `false` only the partitions are used, and a table that has no other source fails with a
  message saying `cache.abf` was not read. `data_source` in the result names the main one
  (`DataModel`, `bicraft-data`, `cache.abf` or `partitions`): a project's tables may come from both files. Decoded columns are cached with the viewer's until
  the file changes.
- **Query**: `[DEFINE …] EVALUATE … [ORDER BY …] [START AT …]`, several `EVALUATE`s allowed. The
  query is validated against the model first (as `dax.validate_query`); an invalid one is refused
  with its diagnostics. `DEFINE MEASURE` adds (or overrides) a measure for this query only,
  `COLUMN` computes a column for each row, `VAR` is evaluated once and seen by the `EVALUATE`s (not by
  measures). A `TABLE T` is evaluated once too, and is then a table like the model's, without
  relationships: `T[c]` in the result, and in any function that takes a column; one named like a model
  table hides it, and is refused where a measure of the model reads that one. A `TABLE … WITH VISUAL SHAPE` is densified and its `COLUMN`s are
  visual calculations ([visual-calculations.md](../formats/visual-calculations.md#queries-with-a-visual-shape-2026-12-23)).
  `DEFINE FUNCTION` defines (or overrides) a user-defined function
  for this query, and calls of the model's functions are evaluated ("DAX user-defined functions"
  below); `@parameters` are refused. The model is not changed.
- **Result**: `{results: [{columns: [{name, type}], rows: [{name: value}], row_count, truncated, past_currency?}],
  data_source, older_rows?, elapsed_ms, detail?, aggregations?, warnings?}`, one entry per `EVALUATE` (`elapsed_ms` is
  not given to a server's readers held to model roles). `older_rows` lists the tables it may read whose rows are older
  than the model, until a refresh; `past_currency` the columns with an amount past 922,337,203,685,477.5807, the largest one
  Power BI can hold: it is exact here, and Power BI Desktop shows another value (`warnings` says so). Columns of the model and of the query's tables are
  named `Table[Column]`, other columns `[Name]`, as the engine's clients show them. Types are TMSL names
  (`int64`, `double`, `decimal`, `dateTime`, `string`, `boolean`). Blank is `null`, dates are ISO text
  (`2024-02-29T00:00:00`), currency is a number, infinities are `"Infinity"`/`"-Infinity"`. `row_count`
  counts every row (after `START AT`); `rows` stops at `max_rows`.
- **Never a wrong number**: a function or construct the evaluator does not handle is an error
  naming it (`not supported by bicraft's DAX evaluator: …`; the functions refused:
  [formats/dax-functions.md](../formats/dax-functions.md#functions-refused)).
  Evaluation errors the engine also raises (text to number, a table where one value is expected)
  are errors too.
- **Caps**: `max_rows` (default 10,000, at most 1,000,000 per `EVALUATE`), `timeout_ms` (default
  30,000, at most 600,000), 200 billion row visits, 50 million grouping combinations per
  `SUMMARIZECOLUMNS`, 2 million rows for a `GENERATESERIES` or a calendar, 134,217,728 for a table the query
  puts together (`CROSSJOIN`, `GENERATE`, a join), 20 million result cells, 1 MB of query
  text. A question stops within a fraction of a second of its limit, or of its caller's leaving. `timeout_ms` counts the evaluation, not loading the model's data (a table's rows, a
  column), which it never interrupted.

Agreement with Analysis Services on a corpus of queries is measured in `docs/dev/dax-oracle.md`.

### Query detail

`dax.evaluate {query, detail: true}` (CLI `bicraft-cli dax-query PATH QUERY --detail`, MCP
`evaluate_dax_query {detail: true}`) also returns `detail`: where the query spent its time in
BIcraft's own engine. These are BIcraft's measurements of itself, from a monotonic clock; they
are never compared with another product's and use no other product's trace format.

- **Two parts**: `total_ms`, `storage_ms` (the requests the evaluator made to BIcraft's column
  store: grouped scans of the decoded columns, their caches and report-derived aggregations) and
  `evaluation_ms` (the rest: parsing the plan, filter contexts, iterators, building the result).
  A request made inside another (`level` > 0) is listed but counted once, in its parent, so the
  two parts add up to the total.
- **Counts**: `storage_requests`, `cache_hits` (top-level requests answered from a cache or an
  aggregation table), `rows_scanned` (rows the column store read), `rows_materialized` (rows
  it handed to the evaluation: groups, combinations, distinct values, visible rows),
  `work_units` (the steps the evaluator counts against its cap on work) and `rows_one_by_one` (the
  rows evaluated one at a time: 0 for nearly every query since 2026-12-28, whose engine takes them by
  blocks). A reader held to model roles is told neither of the last two, as the times.
- **`requests`**, in the order they started, each `{kind, function?, table, columns, group_by,
  filters, rows_scanned, rows_returned, ms, cache, level, answered}`: `kind` is `aggregate` (one
  aggregation of a column, `function` `SUM`, `DISTINCTCOUNT`…, grouped by the filters' columns
  that map to its rows), `sums` (several sums of one table in one pass), `terms` (an
  iterator over a sum of products, such as `SUMX(Sales, Sales[Amount] - Sales[Quantity] *
  RELATED(Product[Price]))`, added from one aggregation per product, listed inside it), `iterate`
  (any other row iterator's scan: the rows by the values its expression reads, which is then
  evaluated once per combination returned; that evaluation is not in the request's time), `group`
  (combinations of columns), `values` (distinct values among the visible rows), `rows` (visible
  rows), `all` (`ALL` of columns) or `table` (a `SUMMARIZECOLUMNS` whose items are all
  aggregations, answered whole from the table an earlier query with the same text and filters
  kept). `filters` describes each filter pushed into the request
  (`'Product'[Category] = "Bikes"`, `'Date'[Year] in 3 values`, `'Sales': 40 of 1000 rows`).
  `cache` is `miss` (scanned and kept), `hit` (kept from an earlier request, this query's or a
  previous one's until `dax.clear_cache`), `derived` (folded from a kept scan grouped by more
  columns), `aggregation` (a report-derived aggregation table) or `none` (not a cached kind).
  `answered: false` marks a request the column store declined after doing some work (it
  was asked otherwise); declines that did nothing are not listed, nor a cell's
  own value read from its filter without the column store (`HASONEVALUE` in each cell of a
  grouping).
- **Caps**: 10,000 requests per query (500 per visual in the Performance analyzer), 32 filters
  per request; the rest is counted in `requests_dropped`.
- **Cost**: when `detail` is off, each hook is one test of an empty option; the overhead
  measured on the engine bench is in [engine.md](../dev/engine.md#query-detail).
- **Visuals**: each event of the Performance analyzer (`perf.results`, `perf.refresh`) carries
  the same `detail` for the visual's evaluation, its five slowest requests only unless `requests:
  true`. Both hold `aggregations` when the model has
  aggregation tables the values read (the tables that answered, or why they missed:
  [formats/model-objects.md](../formats/model-objects.md#aggregation-hits-2026-12-20)). In the app,
  the DAX query view's *Query detail* button makes Run ask for it and shows it beside the
  results; the Performance analyzer shows it in each unrolled row: a bar of the two parts with
  their times in words, the counts, and the table of requests.

### DAX user-defined functions

[formats/dax-udf.md](../formats/dax-udf.md). Each is one undo step and needs a model with tables;
the compatibility level is raised to 1702.

- **`function.add {name, expression? | body? + parameters?, description?, hidden?, force?}`**:
  `expression` is the whole `(a : SCALAR NUMERIC, b = 0) => body`; or `body` with `parameters:
  [{name, type?, subtype?, mode?: val|expr, default?}]`. The definition is validated as `DEFINE
  FUNCTION name = …` against the model (invalid DAX is refused unless `force`); names follow
  Learn's rules (letters, digits, underscores, periods for namespaces, not a DAX function);
  recursion is refused. Returns `{function: {name, expression, parameters, body}}`.
- **`function.set {name, …}`**: the same keys; a `body` alone keeps the parameters, `parameters`
  alone keep the body; `description: null` clears it. The model's DAX that calls the function and
  no longer validates is listed in `broken`.
- **`function.rename {name, new_name}`**: calls in measures, calculated columns and tables, row
  filters, calculation items and other functions follow (`calls_rewritten`), and so do the
  report's report-level measures (`report_calls_rewritten`). `model.validate` lists a function
  whose definition no longer validates (`kind: "function"`).
- **`function.rename_parameter {name, parameter, new_name}`**: the declaration, the uses in the
  body and the `@param` tag of the description follow (`uses_rewritten`, `doc_updated`); callers
  pass arguments by position and do not change.
- **`function.references {name, parameter?}`** (read-only): `references: [{kind, table, name,
  line, column, text}]`, the calls of the function, or with `parameter` its uses in the definition
  (`declared` is where it is declared).
- **`function.remove {name, force?}`**: refused while DAX calls it (`used_by`), unless `force`.
- Calls are checked by `dax.validate` and every measure edit: too few or too many arguments
  (`wrong-argument-count`), a table for a scalar parameter or a scalar for a table one
  (`argument-type`). Measures and queries that call a function are evaluated.

### TMDL scripts (the TMDL view)

[formats/tmdl-view.md](../formats/tmdl-view.md).

- **`tmdl.script {objects?: [{kind, name, table?}]}`** (read-only): a `createOrReplace` script of
  model objects (`model`, `table`, `column`, `measure`, `hierarchy`, `partition`, `function`,
  `expression`, `relationship`, `role`, `perspective`, `culture`); a table's members go under
  `ref table`. Without objects, the whole model. Returns `{script, count}`.
- **`tmdl.apply {script, force?, upgrade?}`**: applies a `createOrReplace` script in one undo step
  (`upgrade: false` refuses a script that needs a higher compatibility level, instead of raising it). Each
  declared object is added, or replaces the model's object of that kind and name with all its
  descendants; members under `ref table T` replace or add T's. A script that does not parse, an
  unknown `ref` table, an object it cannot apply, a relationship, sort-by column, hierarchy level or role
  left without its table or column, or DAX that does not validate (unless `force`)
  changes nothing, and the error says `line L, column C: …` in the script. Under `ref table`,
  `ref measure`, `ref column`, `ref hierarchy` and `ref calculationGroup` apply a KPI, an
  annotation, a level or a calculation item alone. An object carrying the lineage tag of a model
  object of another name renames it first (DAX and the report follow). Returns `{applied:
  [{kind, name, table?, action: added|replaced|renamed, from?}], removed? (what a replaced parent no
  longer has), warnings, diagnostics}`.
- **`tmdl.check {script}`** (read-only): what `tmdl.apply` would do, without changing the
  session: `{problems: [{severity, line, column, end_line?, end_column?, message, object?}] (the
  end: where a DAX diagnostic's span ends), applies, changes: [{kind,
  name, table?, action (as `tmdl.apply`'s, or `removed`), from?, before?, after?}], notes, compatibility?
  (the level the script needs and the objects that need it)}` (the TMDL view's Problems pane and
  Preview).
- **`tmdl.scripts {}`** (read-only) and **`tmdl.set_scripts {tabs: [{name, text?}],
  default_tab?}`**: the TMDL view's script tabs, saved by `file.save` in a PBIP project's
  `<Name>.SemanticModel/TMDLScripts/` (one `.tmdl` file per tab, `.pbi/tmdlscripts.json`), as
  `dax.queries` / `dax.set_queries` do for the DAX query tabs.
- **`tmdl.format {script}`** (read-only): the script laid out anew by BIcraft's TMDL writer, as
  `tmdl.script` writes objects (a `database` or `model` entry: the whole model); the result must
  read back to the same objects and definitions, else an error. A script that does not parse is
  an error with `line L, column C`. Returns `{script, changed}`.

## Data view reads (ROADMAP M11.17)

Read-only commands behind the app's Data view ([interface.md](../dev/interface.md#data-view) "Data view"), its Power Query
editor and a visual's right-click menu, also useful to an agent; `visual.add_analysis` alone changes the
report. Each other one runs on a shared session (`bicraft-cli serve` runs several at once) and
is skipped by auto-recovery (`replay: Skip`); readers may run them, except `query.preview` with
`allow_connectors`.

- **`table.rows {table, offset?, limit?, columns?, sort?, filter?}`**: one page of a table's rows (`limit`
  1–10,000, default 100) from the same data `dax.evaluate` reads (the PBIX `DataModel`, a PBIP's data, the
  partitions). `sort` is one column (`{column, descending?}`), `filter` a list of conditions that must all
  hold: `{column, values: [...]}` keeps those values (`in`), `{column, op, value}` compares (`=`, `<>`,
  `>`, `>=`, `<`, `<=`, `contains`, `not_contains`, `starts_with`, `not_starts_with`, `ends_with`,
  `not_ends_with`, `not_in`, `blank`, `not_blank`; text without regard to case, dates as ISO text), and
  `{column, any: [{op, value}]}` (1 to 8 tests) keeps a value that passes one of them: the Data view's
  Text, Number and Date filters send their Custom filter's two tests as two conditions (And) or one `any`
  (Or). Both are view state: the model is not changed. Returns `{table, available, columns: [{name,
  data_type, kind: data|calculated, format_string, summarize_by, data_category, sort_by_column, hidden,
  available, computed?, reason?}], rows: [[...]], offset, limit, row_count, total_rows, sort, filtered,
  order_cached, elapsed_ms}` (no `elapsed_ms` for a server's readers held to model roles; `available:
  false` with a `reason` when the table has no data). How it stays fast on tens of millions of rows: a
  page without a sort or filter reads `limit` codes per column; a sort ranks the column's distinct values
  once and orders the rows with a counting sort (stable: equal values keep the table's order; blank first
  ascending, last descending); a filter is evaluated once per distinct value, then the rows are read in
  blocks of 65,536 codes; the order is kept in the session (four of them) until the data or the model
  changes, so the next pages are lookups (`order_cached: true`). The order and the block buffers are
  reserved against the process' memory limit (`BICRAFT_MEMORY_LIMIT`) first, and the session drops them
  before its columns when memory is short. A calculated column the data does not hold is computed by the
  DAX evaluator for the page's rows only; sorting or filtering on it computes it over the table (up to
  2,000,000 rows, else refused with the reason) and keeps it. Measured by `table_rows_bench`
  ([benchmarks-log.md](benchmarks-log.md), "Data view paging").
- **`query.preview {name | expression, partition?, step?, queries?, limit?, data_root?, allow_connectors?,
  timeout_ms?, scalar?, sort?, explain?, refresh?}`**: the first rows (default 1,000, at most 10,000) of a
  Power Query query, as the Power Query editor previews it, without loading anything: a shared expression
  (`name`), a table's M partition (`name` of the table, `partition` to pick one), or M text; `step` stops
  at one of its steps, and `queries: [{name, expression}]` are drafts read in place of the model's queries
  of those names. Evaluated by BIcraft's M evaluator as `Table.FirstN(query, limit + 1)` (a source that
  folds a row limit reads no more; local steps run on the first rows only where they allow it,
  docs/formats/data-sources.md "First rows only"), with the model's other queries, parameters and culture;
  files only under `data_root` (else the session's). External connectors run only when named in
  `allow_connectors`, as for `model.refresh`: such a run counts as writing for the server's roles (a
  reader is refused) and runs exclusively, and a server refuses it unless it allows network access
  (`BICRAFT_SERVER_NETWORK`). Returns `{name, step, source: query|table|expression, columns: [{name,
  data_type, date_kind?}], rows, row_count, truncated, scalar, sort, connectors, kept_steps,
  evaluated_steps, elapsed_ms}`; a query that is not a table (a parameter, a Statistics step) is an error
  saying so, unless `scalar: true` asks for it as one cell (column `Value`; a record, list or function
  shows as `[Record]`, `[List]`, `[Function]`), with `scalar: true` in the answer. `sort: {column,
  descending?}` sorts the whole query on that column before the row limit (`Table.FirstN(Table.Sort(query,
  {{column, Order.Descending}}), limit + 1)`, so a source that folds a sort sorts it), named in the
  answer's `sort`; a column the query does not have is an error. A sort over a CSV file reads the file in
  regions and keeps the first rows in a bounded heap, so a file larger than the byte cap previews after a
  sort ([formats/data-sources.md](../formats/data-sources.md), *First rows only*). The Data view's header
  menu sends it when the preview holds fewer rows than the query (`truncated`), and sorts the rows it
  holds otherwise. `explain: true` (the Power Query editor sends it) adds where an M error starts, see *M
  error context* below: the answer gains `errors: [{column, count, context}]`, the error values each
  column holds (shown as null in `rows`), the first ten with their context; and a query that fails with an
  M error answers with no rows and `error: {message, context}` instead of failing the call (`message` is
  the error the call would give). Without it, a call that fails with an M error gives the same message,
  followed by the context as lines of text. The session keeps the table of each step a preview evaluated
  whole, and a later preview of a query holding that step (same M up to it, whatever its steps' names,
  same other queries and settings, files unchanged on disk) starts from it (G221,
  [formats/data-sources.md](../formats/data-sources.md), *Step tables kept between previews*): the answer's
  `kept_steps` lists the steps read from kept tables, `evaluated_steps` those evaluated; `refresh: true`
  drops every kept table first. A run given its own cancel flag (`Session::execute_with_cancel`; on a
  server, the request's connection closed; the Power Query editor raises it when a newer step is shown)
  stops where the evaluator checks its time budget and fails with "cancelled by the client".
- **M error context** (gap G124; BIcraft's own): `{step, step_index, expression (the step's M,
  cut to 400 characters), span: {start, end (byte offsets of the step's M in the query), line,
  column}, reason, message (the M error's reason and message, never changed: M code matches on
  them), row? (0-based) and column? (an error value in a cell), value? (what the step read
  there, from the step it reads, a text cut to 60 characters; null when that step has no such
  cell), suggestion: null | {kind, text (BIcraft's own words), …}}`. `step` is where the error
  starts: the query is evaluated at each step from the last back, and the earliest of the
  steps that end with the same error (the same reason and message) is it: an earlier step that
  fails with another error, an error value a later step does not read, is not. The kinds:
  `type_change` (`type`, `column`: a type change over a value that is not a number or date),
  `missing_column` (`column`, `closest`: the existing column of the step it reads nearest by
  name, a renamed or removed column),
  `missing_file` (`path`), `key_not_found` (`key`, `closest`: a record field, or a table row
  looked up by key, such as a sheet name). Finding the context takes at most 15 s (or the
  call's `timeout_ms` when lower), the steps read as many rows as the call. `model.refresh`
  appends it as the same lines of text after a failing import table's message, its steps read
  10 000 rows within 15 s (see *Refreshing data with BIcraft*).
- **`visual.rows {page, visual, offset?, limit?, search?, as_table?}`**: a window of a visual's rows past
  those the snapshot gives (`SnapshotLimits::data_rows_per_visual`, 1,000): its `data` as the snapshot
  gives it (`columns`, `rows`, `total_rows`, `truncated`, `totals`, `cell_styles`, …), its rows from
  `offset` (0 to 2,000,000,000, default 0) in the visual's order, at most `limit` (1 to 1,000, default
  1,000), with `data.offset`. It is evaluated as the snapshot evaluates the visual, under the reader's
  state (slicer selections, cross-filters, View as): the whole result is read and sorted, so `total_rows`,
  `truncated` and a table's `totals` are the whole result's in every window (`total_rows` null with
  `total_rows_over`, the number the visual has more rows than, when a table past the evaluators' limits
  gives its first rows only); an offset past the last row gives no rows. With `as_table: true` the window
  is a range of the rows of the visual's result whatever its type, as a table lists them, without its
  subtotals, totals and highlights: what the app's Show as a table reads. Every window is cut from the
  visual's whole result, evaluated once and kept between window reads (at most 16 results and 256 MiB for
  all the callers of a session, the least recently used going first, or a larger one alone, up to 1 GiB),
  keyed by what it depends on (the data, the model, the visual, the filters under the reader's state, the
  clock, whose rows were read: View as, a server's roles), so visual calculations and "Show value as" are
  computed over every row. A whole result has at most 5,000,000 rows (2,000,000 when the visual groups by
  several columns of many values, 1,000,000 where it has sparklines, anomalies or a forecast, or reads a
  DirectQuery source's groups; [render.md](../dev/render.md#results-past-a-million-rows)).
  Past them, a table, a multi-row card or a one-field slicer without calculations is read up to its row
  1,000,000, and a window that reaches it says so: `data.unread` = {`from`: the first row not read,
  `why`}, with the rows before `from` only (none past it); every other visual answers `status:
  "unsupported"` with the `reason`. `search` (a slicer of one field, a table or a multi-row card; at most
  200 characters): the rows whose first value holds the text, case ignored (a text as it is, a number
  without its format), `total_rows` their count and `data.search` the text; refused on other visuals. Each
  window is cached like the snapshot's data. A matrix (`pivotTable`) counts its body rows instead:
  `offset` and `limit` are body rows (members, subtotal rows, leaves, in the order drawn), built from its
  whole result (of at most that many rows, else `unsupported`; a matrix without row fields too); its
  `rows` are the leaves of the window's members, its `subtotals` the levels of those members and of the
  members above the window's first row, the grand total's levels whole, and `data.body` = {`rows`: every
  body row, `lead`: the rows above the window its data also gives, `count`: the window's body rows,
  `depth`: the deepest level shown}; `truncated` says body rows follow. A column, bar or combo chart, a
  waterfall with a breakdown and a line, area, stacked area or 100 % stacked area chart count their
  categories instead: a window is `limit` categories from category `offset` (in order of first appearance
  in its result, the renderer's order; an axis expanded several levels: its values at every level), every
  series of each, at most 5,000 rows, cut from its whole result (of at most that many rows), and
  `data.categories` = {`all`: every category, `offset`, `lead`: categories given above the window,
  `count`: the window's, `series`: the legend's values over the whole result, in order of first
  appearance}; a waterfall's `offset` and `limit` count its steps, its window starts on the category that
  holds step `offset`, gives the one before it (`lead` 1: its first steps change from it) and
  `categories.steps` = {`all`, `offset`: the steps before the window, `count`}. A chart with small
  multiples counts its multiples, in the grid's order: `data.multiples` = {`all`, `offset`, `count`,
  `series`: the legend's values over the whole result, which keep their colours from one window to the next}. A
  chart over a continuous axis gives its whole range in one window, its points reduced: `categories.count`
  those kept, `categories.sampled` every one. A waterfall without a breakdown, over a continuous axis or
  expanded several levels, a chart without a category field and a result past those rows answer `status:
  "unsupported"` with the reason. A hierarchy slicer (a slicer of several fields) counts its top-level
  items the same way: its window is `limit` values of its first field from item `offset`, every row of the
  levels under each, in `data.categories` (`all`, `offset`, `lead` 0, `count`). The app reads a table's, a
  matrix's, a multi-row card's and a slicer's rows, a hierarchy slicer's items and a chart's categories
  with it as the reader scrolls past the first 1,000 (`crates/ui/src/visual_rows.rs`,
  [interface.md](../dev/interface.md#clicks-and-scrolling-on-a-page)); read-only, allowed under model roles (it reads the data through
  them, as the snapshot does).
- **`visual.records {page, visual, point?, points?, measure?, limit?, sort?}`**: See records of a data point (the visual's
  right-click menu in the app). `point` is what the renderer's hit map gives a click, as
  `view.interact` `select` takes it (`[{c, v}]`); a mark that stands for several points (a
  histogram bin, a Venn set of BIcraft's visuals) also gives `points` (at most 100,000, or the set of rows that a mark of more than 200 sends,
  [interface.md](../dev/interface.md#selecting-data-points)), and the rows are
  then those of every point (`EVALUATE UNION(CALCULATETABLE(…), …)`, one per point, past 200 one `TREATAS` of their values; the answer's
  `points` counts them); `measure` is the clicked mark's value (its data column `c`, which a
  column, bar, line, area or combo chart's mark and a table's value cell give in their hit as
  `measure`, or a measure's name; default the visual's
  first measure, named in the answer's `measure`); the rows are those of the table the visual
  summarizes (the table that measure's expression reads, the one `RELATED` reaches the
  others from when it reads several, following the measures it calls when it reads none; else
  its home table; else its first aggregated or grouping column's table) under the point's
  values, through the model's relationships, computed by the DAX evaluator
  (`EVALUATE CALCULATETABLE('Sales', 'Product'[Category] = "Toys")`, in `query`; a text of a table read live from its
  source, and a list of texts over several tables, by `TREATAS`: `=` would take `É` for `é`). When that
  measure has a detail rows expression, its rows are those of the expression instead
  (`CALCULATETABLE(<the expression>, …)`, `detail_rows: true`; one that fails falls back to the
  table, named in `not_applied`).
  The report's, the page's and the visual's filters and the page's slicer selections (the
  reader's view state included) are added as filter arguments (`FILTER(ALL(col), cond)`, a top N
  as `TOPN` under the other filters; listed in `filters`, `filters_applied: "point and
  filters"`). A filter on a measure or an aggregation keeps the points it keeps:
  `CALCULATETABLE(FILTER(VALUES(<grouping column>), [Total] > 50), <the column filters>)`
  (`SUMMARIZE` of the records' table by the grouping columns when there are several), so the
  measure is computed under the other filters as the visual computes it. Grouping columns the
  records' table cannot reach through `RELATED` (a table with no relationship, the many side)
  do not filter its rows: a point is kept when one of its combinations with their values meets
  the condition (`FILTER(VALUES('Product'[Category]), NOT(ISEMPTY(FILTER(VALUES('Region'[Name]),
  [Total] > 75))))`). On a card (no grouping column the records' table reaches) the condition is
  computed once, under the other filters: when it fails the card is blank and the records are
  empty (`FILTER(ALL(<a column>), FALSE())` in `query`). A condition over
  columns of several tables (a hierarchy slicer's tuples, an `Or` across tables) filters the
  records' rows, the other tables' columns through `RELATED` (`FILTER('Sales',
  RELATED('Product'[Category]) = "Games" || Sales[Amount] > 35)`) when they are on the one side
  of active relationships from it. When another visual's selection cross-highlights the visual,
  the rows are those of the highlighted part (the selection is added as a filter, as the
  highlight is computed) and `cross_highlight` names the source; a cross-filter applies as a
  filter. A conjunction that cannot be applied whole (a measure condition `&&` a condition on a
  column the visual does not group by, a condition over a table `RELATED` cannot reach `&&`
  others) is applied as its conjuncts, each on its own. A measure condition that also reads
  columns the visual does not group by, under `||` or `NOT`, is tested per underlying row:
  `FILTER(SUMMARIZE('Sales', 'Product'[Category], 'Product'[Color]), CALCULATE([Total],
  REMOVEFILTERS('Product'[Color])) > 75 || 'Product'[Color] = "Blue")`, the columns read from
  the row and the measure being its point's (the row's values of those columns removed, the
  filters on them put back), when the records' table reaches those columns. What cannot be
  applied (a condition over a table `RELATED` cannot reach under `||` or `NOT`, a measure
  condition reading a column the records' table cannot reach) is named in `not_applied`, each
  reason followed by the condition written out (`…: 'Product'[Category] = "Toys" ||
  'Region'[Name] = "North"`). `sort: {column, descending?}` sorts all the records on that
  column of the answer before the row limit (the query again with `ORDER BY`), as the Data
  view's header menu sends it when the records hold fewer rows than the source. Returns `{page,
  visual, table, detail_rows, measure, point, points, query, columns, rows, row_count, truncated,
  filters_applied, filters, not_applied, cross_highlight, sort}`.
  Following the highlight is BIcraft's choice, not yet compared with Desktop's See records on a
  cross-highlighted visual.
- **`visual.analyze {page, visual, point, kind?, fields?, measure?, pairs?, bins?, top?}`**: Analyze a data point (the
  visual's right-click menu in the app, *Analyze this point*): BIcraft's own ranking of the model's
  columns, not Power BI's result ([analyze-point.md](../dev/analyze-point.md)). `kind: "change"` (the
  default on a date or number axis) compares the point with the previous point of its axis and
  scores each field by how much of the change one of its values carries; `kind:
  "distribution"` (the default on a categorical axis) scores each field by the total variation
  distance between its shares under the point and the mean of its shares under the other
  points. The visual's filters, slicers and the model's relationships apply. Returns `{kind,
  measure, point, change | value, candidates: [{field, score, member, …}], skipped: [{field,
  reason}], estimate}`; a point that cannot be analyzed (the first point of a change, a change on
  a categorical axis, no measure) is an error.
  `measure` picks the measure analyzed; `fields` may name measures, which are also candidates by
  default when the visual shows them; `pairs: true` scores pairs of the best columns; decimal
  columns are cut into `bins` ranges (default 5, `0` for none). Each candidate has a `kind`
  (`column`, `binned`, `pair`, `measure`).
- **`visual.add_analysis {page, visual, point, …, rank?, x?, y?, width?, height?}`** (the
  right-click menu's *Add the explanation as a visual*): adds the explanation of that rank
  (default the best one a visual can show) to the page as a new visual, in one edit; BIcraft's
  own choice of chart ([analyze-point.md](../dev/analyze-point.md#add-the-explanation-as-a-visual)).
- **`visual.explain_anomaly {page, visual, point?, compare?, fields?, top?}`**: Explain an
  anomaly that a line chart's Find anomalies flags (an anomaly's right-click menu in the app,
  *Explain the anomaly*): BIcraft's own explanation of its own anomaly estimate, not Power BI's
  ([analyze-point.md](../dev/analyze-point.md#explain-an-anomaly)). Without `point`, the anomaly furthest
  outside its expected range. `compare: "expected"` (the default) runs each field's values
  through the same detection as the line and scores the field by how much of the members'
  deviations from their expected values one of its values carries; `compare: "previous"` is
  `visual.analyze`'s change from the previous point. Returns `{compare, measure, anomaly: {at,
  value, expected, low, high, deviation, direction}, anomalies, candidates, skipped, estimate}`;
  a visual without anomaly detection, a point that is not an anomaly or a line without one is an
  error.

`column.add` also takes a calculated column without `data_type`: the type is the expression's
(the DAX checker's result type; text when it depends on the rows), as Desktop's New column
infers it.

## Model reads

`model.summary` stays the compact listing (names, data types, measures, relationships, row
filters). The detailed reads return every property the model holds, in one stable snake_case
shape (`bicraft-cli describe model.get` lists every key):

- `model.get {detail: "summary"}` (default): model properties (`culture`, `default_mode`,
  `discourage_implicit_measures`, `source_query_culture`, ...), `counts` of every kind of object,
  and one line per table (`kind`: `data`, `calculated` or `calculation_group`, column / measure /
  hierarchy counts, partitions with mode and source type).
- `model.get {detail: "full"}`: the same model properties plus every table as `table.get`
  returns it, every relationship as `relationship.list` does, roles (members, table permissions
  with row filters, metadata and column permissions), shared expressions (M queries and
  parameters), perspectives, cultures, data sources, query groups and functions (these five as
  the TMSL objects the file holds), model annotations, and the database properties.
- `table.get {name}`: `columns`, `measures`, `hierarchies` (levels with their columns),
  `partitions` (`mode`, `source_type`: `m`, `calculated`, `query`, `entity`, `policyRange`, ...,
  `expression`: the M or DAX text, `data_view`, `query_group`, `data_source`, other `source`
  properties), `calculation_group` (`precedence`, selection expressions and `items` with their
  ordinal, expression and dynamic format string), `refresh_policy`, `data_category`, `hidden`,
  `is_private`, `show_as_variations_only`, `exclude_from_model_refresh`, lineage tags.
- `column.get {table, name}`: `kind` (`data`, `calculated`, `calculated_table_column`), `data_type`,
  `source_column`, `expression`, `format_string`, `display_folder`, `summarize_by`, `sort_by_column`,
  `data_category`, `description`, `hidden`, `is_key`, `is_unique`, `is_nullable`, `is_available_in_mdx`,
  `is_name_inferred`, `is_data_type_inferred`, `is_default_label`, `is_default_image`, `keep_unique_rows`,
  `alignment`, `source_provider_type`, `encoding_hint`, `lineage_tag`, `source_lineage_tag`,
  `alternate_of`, `variations`, and the `relationships` that use it.
- `measure.get {name, table?}`: `expression`, `format_string`, `format_string_definition` (the
  dynamic format string's DAX), `display_folder`, `description`, `hidden`, `data_type`, `data_category`,
  `is_simple_measure`,
  `detail_rows_definition`, `kpi`, lineage tags.
- `relationship.list {table?}`: `from` / `to` (`Table[Column]`, and the four parts),
  `is_active`, `cross_filter` (`single`, `both`, `automatic`) with the TMSL
  `cross_filtering_behavior`, `from_cardinality` / `to_cardinality`,
  `security_filtering_behavior`, `rely_on_referential_integrity`, `join_on_date_behavior`.
- **Refresh state.** When the open file has stored data (a PBIX `DataModel`, a PBIP's rows of its last `model.refresh`
  or its `.pbi/cache.abf`), `table.get` and `model.get {detail: "full"}` add read-only `refresh` blocks for the rows the
  session shows: read from the backup's `metadata.sqlitedb`, or, for a table read from the last `model.refresh`, that
  refresh's time (`source: "bicraft-data"`, no modified times): each partition gets `refresh: {state, state_code,
  refreshed_time, modified_time, error_message}` (`state`: the TOM name, `Ready`, `NoData`,
  `CalculationNeeded`, `SemanticError`, `EvaluationError`, `DependencyError`, `Incomplete`,
  `ForceCalculationNeeded`; `error_message` as the engine stores it, an XML list of HRESULTs and
  arguments), each table `refresh: {last_refresh, modified_time, structure_modified_time}`, and
  the model `refresh: {source, last_refresh (latest partition refresh), last_data_change,
  last_schema_change, modified_time, structure_modified_time, partition_count,
  partitions_not_ready: [{table, partition, state}]}`. Times are ISO-8601 UTC
  (`2026-10-14T09:30:00.123Z`); `null` means never refreshed. Objects are matched by name, so a
  partition added since the last save has no block; a PBIT, a `model.bim`, a project that has neither
  or a new model has none. `model.storage_stats` reports the stored backup's own values on its
  partitions and as `refresh`. BIcraft's own saves write `Ready` and the save time for the
  partitions whose data they materialize and keep the stored values otherwise (details:
  `docs/formats/metadata-sqlitedb.md`, "Refresh state").
- **The same state in DAX.** `dax.evaluate` runs `INFO.PARTITIONS()` (`RefreshedTime`, `State`),
  `INFO.TABLES()`, `INFO.MODEL()`, `INFO.COLUMNS()` (`ModifiedTime`, `StructureModifiedTime`),
  `INFO.MEASURES()` and `INFO.RELATIONSHIPS()`, with the values above as DAX date/times (UTC; blank when
  never refreshed), the four `INFO.VIEW.*` and 36 functions over the model's other objects (roles,
  hierarchies, calculation groups, translations…). Only a query may call the `INFO.*` functions
  other than `INFO.VIEW.*`, as in Power BI: a measure, calculated column or table that uses one
  is refused (`info-query-only`). Columns and values: `docs/formats/dax-functions.md`, "INFO
  functions".
- **Refresh info table.** To show the last refresh in a visual, `table.add_refresh_info
  {name? = "Refresh info", measure? = true, measure_name? = "Last refresh", hidden? = false}`
  (Model tab, Calculations, "Refresh info table") adds an ordinary import table: one row from a
  Power Query query, `#table(type table [#"Last refresh (UTC)" = datetime, #"Last refresh
  (local)" = datetime], {{DateTimeZone.RemoveZone(DateTimeZone.UtcNow()), DateTime.LocalNow()}})`,
  which Power BI Desktop, the service and `model.refresh` evaluate at each refresh, and a measure
  `MAX('Refresh info'[Last refresh (UTC)])` formatted `General Date` (each viewer's culture shows
  it its own way). It is the author's choice: nothing adds it by default. In the service
  `DateTime.LocalNow()` is the service's clock (UTC), so the measure reads the UTC column. The
  table and the measure are plain TMDL/TMSL and PBIX objects, with nothing specific to BIcraft;
  bind the measure or the columns like any field (`visual.add`, the field pickers). Refused when
  the table or the measure name is taken; one undo step.
- **What-if and field parameters.** Model tab, Parameters, "New parameter" (Numeric range,
  Fields), as Desktop's Modeling › New parameter. `parameter.what_if {name, min, max, increment,
  default?, data_type?, add_slicer?, page?}` adds the calculated table
  `GENERATESERIES(min, max, increment)`, the measure `[<name> Value]` (`SELECTEDVALUE` with the
  default) and a single-value slicer; `parameter.fields {name, fields: [field | {field, label?}],
  add_slicer?, page?}` adds the table of `("Label", NAMEOF('T'[c]), order)` tuples with its three
  columns and the `ParameterMetadata` and group-by properties, and a slicer of its labels. A
  visual bound to the field parameter shows the fields its slicer chooses (all of them when none
  is). One undo step each; the slicer goes on the active page unless `page` is given, and only
  when the session has a report. `parameter.fix_field {name, field, to?}` points the `NAMEOF`
  that names `field` (as written there, `'T'[c]` or `[Measure]`; it may be missing from the
  model) at `to`, keeping its label and order, or without `to` removes its row (refused for the
  only one); the new expression is validated, one undo step. Shapes: `docs/formats/parameters.md`.
- **Date table generator.** Model tab, Calculations, "New date table" (and the command palette).
  `model.add_date_table {name?, source?, start?, end?, auto?, fiscal_year_start_month?,
  first_day_of_week?, iso_weeks?, culture?, columns?, holidays?, mark_as_date_table?, relate_to?,
  disable_auto_date?, localized_names?}` adds a table of one row per day, `Date` first. By default it is a calculated
  table `ADDCOLUMNS(CALENDAR(DATE(…), DATE(…)), "Year", YEAR([Date]), …)` whose columns are
  `calculatedTableColumn`s, as `table.import {dax}` writes it; `source: "m"` makes it an import
  table whose M query turns `List.Dates` into a table with `Table.AddColumn` steps, as
  `table.import {m}` writes it. Bounds: `start` and `end` (`YYYY-MM-DD`), or `auto` (the default
  without them): the data columns of the model's import tables (not calculated tables, not auto
  date/time tables), rounded out to whole calendar years; years 1900 to 2200, at most 100 years.
  `columns` picks groups: `year` (Year), `quarter` (Quarter, `Q1`…), `month` (Month Number, Month),
  `month_year` (Month Year Number `yyyymm`, Month Year `Jan 2025`), `week` (Week of Year from
  `first_day_of_week`, default the culture's; with `iso_weeks`, ISO Week and ISO Year),
  `day_of_week` (Day of Week Number from the first day, Day of Week), `fiscal` (Fiscal Year named
  by the year it ends in, Fiscal Quarter, Fiscal Month Number, from `fiscal_year_start_month`),
  `holidays` (Holiday: the name given in `holidays: [{date, name}]`, blank on other days; no
  built-in country list). By default every group but fiscal and holidays, which come with their
  params. Month and day names are literals in `culture` (default the model's): the names DAX
  `FORMAT` prints in it for DAX, Power Query's for M. Month, Month Year and Day of Week are sorted
  by their number columns; the number columns are not summarized. `localized_names: true` names the
  columns in the culture's language (French: Année, Mois, Numéro du mois…; English for the others,
  with a warning). `mark_as_date_table` (default
  true) runs `table.set {data_category: Time, key_column: Date}`, checked against the rows;
  `relate_to: ["Sales[Order Date]", …]` adds a many-to-one, single-direction, active relationship
  from each date column to `Date`, refused as `relationship.add {active: true}` refuses a
  duplicate or ambiguous path; `disable_auto_date: true` writes the file's auto date/time off
  (`__PBI_TimeIntelligenceEnabled` = 0, as the Options page does; existing auto date tables stay
  until `column.remove_variation`). One undo step; nothing changes when a part fails. Returns
  {table, source, expression, start, end, rows, columns, culture, first_day_of_week, iso_weeks,
  fiscal_year_start_month, marked_as_date_table, data_checked, relationships, auto_date_time,
  warnings}. The shapes are the ones `docs/formats/parameters.md` (calculated tables) and
  `docs/formats/model-objects.md` (data category, key, sort-by) already describe.
- **Groups and bins.** The Data pane's column menu (New group), Column tools › Data groups, as
  Desktop's New group. `column.group {table, column, name?, kind?, groups?, other?, bin_size?,
  bin_count?, unit?, replace?}` adds a calculated column `<column> (groups)` (a `SWITCH(TRUE, …)`
  of the listed values, `(Blank)`, `Other`) or `<column> (bins)` (numbers by size or into a
  number of bins, dates by years, months, days, hours, minutes or seconds) with the
  `GroupingMetadata` extended property and the `GroupingDesignState` annotation Desktop reads;
  `replace` rewrites a group column (Edit groups), whose definition the snapshot gives as the
  column's `group`. One undo step. `visual.group_points {page, visual, points?, point?, name?,
  group?, other?}` (Group data, the menu of a data point) groups the category values of the points
  selected in the visual (Ctrl+click), else of the point right-clicked, through `column.group`,
  in the same undo step: it joins the group column the visual shows as a `GroupRef`, else it makes
  a new one (`<column> (groups)`, `… 2`) and shows it as a `GroupRef`, in the legend of a chart
  with none, else in the grouped column's place. As Desktop, it refuses tables, matrices, points
  of two columns and true/false columns. Shapes: `docs/formats/groups.md`.
- **Include and Exclude.** `visual.include` and `visual.exclude {page, visual, points?, point?}`
  (a data point's menu) take the same points as `visual.group_points` and add one visual-level
  filter card keeping only them (type `Include`) or leaving them out (type `Exclude`): an `In`
  over the points' grouping columns, one row per point, so a point of several fields goes as a
  whole. A visual keeps one card of each type: a further exclusion joins the Exclude card, a
  further inclusion rewrites the Include card; the visual's point selection is cleared. One undo step each. Shape: `docs/formats/pbir.md`, "Include and Exclude".
- **Quick measures.** Home › Quick measure and the Data pane's New quick measure (on a table, or
  on a field, which starts as the base value), as Desktop's Quick measures.
  `measure.quick {kind, params, table?, name?}` writes an ordinary measure from BIcraft's own DAX
  template (aggregates per category, filtered values and their differences, sales from new
  customers, YTD (with a fiscal year end)/QTD/MTD, YoY/QoQ/MoM change, rolling average, running
  total, totals for a category, arithmetic, correlation coefficient, star rating, concatenated
  list), validated by the DAX binder. Time intelligence on a column with auto date/time walks its
  date table's every date (`T[C].[Date]`); on a column that is neither that nor a marked date
  table's, the result warns that only the dates the column holds are seen. One undo step. Kinds,
  parameters and templates: `docs/formats/quick-measures.md`.

Rules of the shape: every key is present; an unset property is `null` and an unset boolean is its
TMSL default (`is_available_in_mdx` and `is_nullable` true, the others false); multi-line TMSL
text is joined with `\n`; every object has `annotations` (`[{name, value}]`) and `extra`, the
properties BIcraft has no key for, by their TMSL name, so nothing the file holds is hidden.

### Translations

A model's cultures carry translated captions, descriptions and display folders of the model,
tables, columns, measures, hierarchies, levels, perspectives, roles and shared expressions
(TMSL `cultures[].translations`, TMDL `cultures/<name>.tmdl`, PBIX `ObjectTranslation` rows;
see [formats/tmdl.md](../formats/tmdl.md) and [formats/metadata-sqlitedb.md](../formats/metadata-sqlitedb.md)).
Linguistic metadata (the Q&A schema) is kept as it is.

- `culture.add {name}` adds an empty culture; `culture.remove {name}` removes it with its
  translations (and its linguistic schema; a note says so for the model's own culture).
- `translation.set {culture, object, property, value}`: `object` is `{}` (the model), `{table}`,
  `{table, column}`, `{table, measure}` (or `{measure}` alone), `{table, hierarchy}`,
  `{table, hierarchy, level}`, `{perspective}`, `{role}` or `{expression}`; names match without
  regard to case. `property` is `caption`, `description` or `display_folder` (columns, measures
  and hierarchies only). `value: null` (or `""`) removes the translation; entries left empty go
  too. The result says whether anything `changed`.
- `translation.list {culture?}`: `cultures` (`name`, `model_culture`, number of `translations`,
  `linguistic_metadata`) and `translations: [{culture, object, property, value}]`, with `object`
  in the shape `translation.set` takes.
- `translations.export {out?, format?, cultures?, missing_only?}`: a spreadsheet for translators
  ([formats/translations.md](../formats/translations.md)): one row per object and property, columns
  `Kind`, `Object` (`'Table'[Name]`, `'Table'[Hierarchy].[Level]`), `Property`, `Default` (the
  model's text) and one per culture (default every culture of the model; a culture it lacks gives
  an empty column; `missing_only` keeps the rows some culture has no translation for). CSV (UTF-8
  with a byte order mark, RFC 4180, a cell starting with `=`, `+`, `-` or `@` written with a
  leading `'`) or XLSX (`format`, else `out`'s extension, else CSV). Without `out` the file comes
  back in the answer (`name`, `media_type`, `data` in base64), so a reader may run it. Returns
  `{path?, format, cultures, rows, missing_only, bytes}`.
- `translations.import {path | data, format?, preview?}`: reads that layout back (CSV with `,`,
  `;` or tab, or the first sheet of an XLSX; at most 32 MB, 200,000 rows, 200 cultures). Rows
  match by kind and full name; each non-empty culture cell sets the translation (an empty cell
  changes nothing; nothing is machine-translated); a new culture column is added when it holds a
  translation (`de-de` becomes `de-DE`; a language that is not in BIcraft's locale tables needs its
  region, as in `cy-GB`, and gives a warning; without one it refuses the file; a header that is no
  culture name is ignored). One undo step;
  `preview` changes nothing. Returns `{preview, format, rows, cultures, cultures_added, changed,
  unchanged, changes: [{row, culture, kind, object, property, before, after}], unknown (rows whose
  object is not in the model), stale (rows whose `Default` is no longer the model's text; applied),
  invalid, duplicates, ignored_columns, warnings?}` with a `*_count` for each list (lists stop at 5,000).
- Renames (`table.rename`, `column.rename`, `measure.rename`, `measure.move`, `hierarchy.set`
  names and levels, `expression.rename`) keep translations attached (`metadata_updated`). An edit
  that removes an object drops its translations and lists them in `translations_dropped`. Every
  culture command is one undo step.
- Perspectives follow the same rules: renames keep their members attached (`metadata_updated`),
  and any edit that removes a table, column, measure, hierarchy or calculation group (directly,
  in a `batch` or through `report.apply`) drops its perspective entries (a removed table's whole
  perspective table) and lists them in `perspective_entries_dropped: [{perspective, objects}]`.
  What else names the object (column groups of calendars, the columns a role hides, group-by columns,
  aggregation mappings, variations, the default measure, a parameter's values column) goes with it, listed in
  `references_dropped: [{kind, table?, name?}]`.
  Undo brings them back.
- Reads in a culture: `model.get`, `table.get`, `column.get` and `measure.get` take `culture`.
  Each object then gains `caption` (its translated caption, else its name) and `translation:
  {caption, description, display_folder}` (`null` where there is none), and shows the translated
  `description` and `display_folder` where there is one; `name` stays the DAX name. The model's
  own culture works without a `cultures` entry (names only); any other unknown culture is an
  error.
- Viewer and render: `view.set_culture {culture}` (or `report.render {culture}` for one call;
  there a culture without translations renders the stored names with a warning instead of
  failing) adds `display_culture` to the snapshot and a `caption` on translated tables, columns,
  measures and visual `fields`; renderers label a field with its `caption` when it has one.
  The UI phrases around them ("by", "Total") follow `view.set_language`.

## Storage statistics and VPAX

`model.storage_stats {table?, columns? (true), segments? (false), row_number? (false),
cache_abf?}` reads the VertiPaq storage of the open file's stored data (a PBIX `DataModel` or a PBIP
`.pbi/cache.abf`;
a PBIT, a `model.bim` or a new model has none and is refused). A new model read from a `.vpax`
file and not saved yet shows the statistics the file records instead (`source: "vpax"`).
Only `metadata.sqlitedb` and the `.idfmeta` segment maps are read, never the column data; a backup too large to decompress in
memory is streamed (`streamed: true`). Per table: `rows`, `total_size` and `percent_of_model`,
`dictionary_size`, `data_size`, `hierarchy_size` (attribute hierarchies, `H$`),
`user_hierarchies_size` (`U$`), `relationships_size` (`R$` kept with the table), partitions
(rows, segments, and the refresh state: `state`, `refreshed_time`, ... as under *Model reads*)
and columns (`data_type`, `encoding`: `hash` / `value`, `cardinality`,
`selectivity`, sizes, segment count; with `segments: true`, each segment's rows, used size,
compression and bits). `relationships` lists each relationship's index size. Sizes are bytes, as
the engine's `DISCOVER_STORAGE_TABLE_COLUMN_SEGMENTS` / `DISCOVER_STORAGE_TABLE_COLUMNS` report
them; how each figure is derived and how it compares with the engine is in
`docs/formats/vertipaq-stats.md`.

`model.export_vpax {path, overwrite?, model_bim? (true), cache_abf?}` (CLI `bicraft-cli vpax PATH OUT.vpax
[--overwrite] [--no-model-bim] [--cache-abf CACHE.abf]`) writes a VPAX file, the open format of VertiPaq
Analyzer read by
DAX Studio, Tabular Editor and Bravo: `DaxModel.json` (the model and these statistics) and
`Model.bim` (the model as TMSL).

## Best-practice analysis

`model.analyze {rules?, default_rules? (true), rule_ids?, severity_min?, max_findings? (10000),
report_rules? (true), model_rules? (true), all_rules? (false), by_rule? (false)}`
(CLI `bicraft-cli analyze PATH [--rules FILE]... [--no-default-rules] [--no-report-rules]
[--no-model-rules] [--rule-id ID]...
[--severity-min 1-5|info|warning|error] [--max-findings N]`; over MCP through `run_command`)
checks the open model against best-practice rules in the BPA rule-file format: a JSON array of
`{ID, Name, Category, Description, Severity, Scope, Expression, FixExpression?,
CompatibilityLevel?}` whose `Expression` is a Dynamic LINQ predicate over the model's objects.

- **Default rules**: Microsoft's 71 best-practice rules (`BestPracticeRules/BPARules.json` of
  microsoft/Analysis-Services, MIT), embedded unmodified. `default_rules: false` leaves them out.
- **Your rules**: `rules` is a rule-file path, a list of paths, or the rules inline (an array, or
  `{"rules": [...]}`). Agent frameworks pass their own rule files this way.
- **Result**: `summary` (rule counts by status, findings by severity), `findings` (`rule_id`,
  `rule_name`, `category`, `severity` `info`/`warning`/`error` and `severity_level`, `object_type`,
  `object` in DAX syntax, `table`; with `by_rule: true` each rule once, its findings under `objects`), `findings_omitted` beyond `max_findings`, `rules` (one entry
  per rule with findings or not fully evaluated: `source`, `status`, `objects`, `findings`, `reason`,
  `fix_expression`; `all_rules: true`: per rule run), `rules_without_findings` (the ids of the others) and
  `invalid_rules` (file entries that are not rules).
- **Status per rule**: `evaluated`; `partial` (some objects could not be evaluated, so findings on
  them may be missing); `not_evaluated` (the expression or every scope is unsupported, with the
  reason); `skipped` (the rule's `CompatibilityLevel` is above the model's). An unsupported
  property, method or regular expression never counts as "no violation".
- `FixExpression` is reported, never applied: make the fix with the editing commands.
- Rules reading VertiPaq statistics through annotations (`Vertipaq_Cardinality`,
  `Vertipaq_RowCount`, ...) only fire when the model carries those annotations.

With a report open, the measures and columns it uses, in a visual, a title taken from a field, a filter or a
report-level measure, are no finding of `UNNECESSARY_MEASURES` and `UNNECESSARY_COLUMNS`, although no DAX of
the model names them: the same uses as `model.unused`'s. What a default rule says of a Power BI model
wrongly or for nothing is left out and counted in the rule's `left_out`
([formats/bpa.md](../formats/bpa.md#findings-left-out)).

The CLI exits with 1 when a rule of severity 3 or more fires. The supported expression subset is
described in `docs/formats/bpa.md`.

**Report rules.** With a report open (a `.pbip`, a `.pbix`, or a report added to the
session), `model.analyze` also runs bicraft's own report rules, category `Report references`,
source `bicraft report rules` (`report_rules: false`, CLI `--no-report-rules`, leaves them out;
`rule_ids` and `severity_min` select them like the others). They find what a rename or a removal
in the model leaves behind, through the same walk of the report as `model.usage`:

| Rule | Severity | Finds |
|---|---|---|
| `REPORT_BROKEN_VISUAL_FIELD` | error | a visual's field (any role) or sort on a table, column, measure or hierarchy level the model lacks |
| `REPORT_BROKEN_FILTER` | error | a visual, page or report filter on such a field (its field or its condition) |
| `REPORT_BROKEN_DRILLTHROUGH` | error | a drillthrough or tooltip page bound to such a field |
| `REPORT_BROKEN_FORMATTING` | error | conditional formatting (or a title from a field) using such a field |
| `REPORT_BROKEN_FIELD_PARAMETER` | error | a field parameter whose `NAMEOF` names an object the model lacks |
| `REPORT_BROKEN_BOOKMARK` | warning | a bookmark's state (filters, selection) naming such a field |
| `REPORT_BROKEN_PROPERTY` | warning | any other report, page or visual property naming such a field |
| `REPORT_STALE_QUERYREF` | warning | a projection whose `queryRef` names another field than the one it projects (case, an aggregation switch and a numeric duplicate suffix are not flagged) |
| `REPORT_STALE_SELECTOR` | warning | formatting keyed (`selector.metadata`) to a queryRef no projection of the visual has: Desktop ignores it |
| `REPORT_DANGLING_INTERACTION` | warning | a page's `visualInteractions` naming a visual that is not on the page |

Each finding adds `location` (`kind` as in `model.usage`, `page` and `page_name`, `visual`,
`visual_type`, `role`, `bookmark`, `query_ref`, `object`, `field_parameter`, whichever apply),
`message` (where, what is missing, and "did you mean" when the model has a near name),
`suggestion` (that name: a close name on the same table, the same name on another table, or a
name it starts or ends with) and, when one command repairs it without touching anything else,
`fix: {command, params}` (one undo step each). A fix that changes what readers see comes with
`fix_changes`, one sentence saying what (a filter that goes counts rows again, a measure is shown
in place of another); the relationship, sort and layout fixes below have it too. Without it, only a
leftover nothing reads goes. Nothing runs a fix by itself.

- a missing field with a suggestion of the same kind (a column for a column, a measure for a
  measure): `report.rebind {from, to}`, which re-points every reference the report makes to it
  (so one fix clears its other findings too); a hierarchy level (`'Geo'[Places].[Town]`) likewise,
  to a near level of its hierarchy, the same level of a hierarchy with a near name, or the only
  level of that name on the table, unless a visual shows both;
- else the reference is removed: `visual.unbind` (the field by its position in its role),
  `visual.clear_filters`, `page.clear_filters` or `report.clear_filters` (the card on the
  field), `report.remove_reference` with `place` `drillthrough` (a drillthrough or tooltip
  page's field), `formatting` (conditional formatting of a visual, a page or the report),
  `bookmark` (the bookmark's entries naming it), `sort` (a visual's sort), `filter` (a card on a
  hierarchy level) or `property` (a list saved elsewhere, such as a matrix's expanded rows),
  offered only when it removes every reference there (tried on a copy);
- `REPORT_STALE_SELECTOR`: `report.remove_reference {place: "selector", page, visual, query_ref}`
  removes the formatting that is keyed to it, which was not applied;
- `REPORT_DANGLING_INTERACTION`: `report.remove_reference {place: "interaction", page, visual}`
  removes the page's interactions with the visual that is not there;
- `REPORT_STALE_QUERYREF`: `visual.fix_query_refs {page, visual}`, unless the field's own
  queryRef is already used in the visual;
- `REPORT_BROKEN_FIELD_PARAMETER`: `parameter.fix_field {name, field, to}` to the suggestion, or
  without `to` (the row goes) when the parameter lists other fields.

A property that is no list (`REPORT_BROKEN_PROPERTY`), and a reference through a query alias whose
table would change, are reported only: rename back (`column.rename` / `measure.rename` with
`update_report`) or edit them. Each fix leaves a report `report.validate` accepts. In the app, Analyze ›
Best practices lists the report findings first, each with Go to
visual (or page), which shows the page and selects the visual, and Fix, which runs the fix and
the analysis again.

**Contrast.** `report.contrast {page?, include_theme?, theme? | builtin?,
min_text?, min_large_text?, min_shapes?, min_series?, failures_only?}` lists the colours the report's
pages put on one another with their WCAG 2.1 ratios, or those of a theme alone, which needs no
report. It is a command of its own because it draws the pages; `project.test`'s `contrast` rule runs
the same check ([ci-tests.md](../dev/ci-tests.md#contrast)). From the CLI:
`bicraft-cli run --cmd 'report.contrast={"builtin":"slate"}'`; in the app, *Check contrast* in the command
palette.

**Model, Power Query and layout rules.** `model.analyze` also runs BIcraft's
own checks of what a model or report opened from a file can hold although the editing commands
refuse to make it: category `Model checks` and `Power Query` (source `bicraft model rules`;
`model_rules: false`, CLI `--no-model-rules`, leaves them out) and `Report layout` (with a report
open; `report_rules: false` leaves them out with the other report rules). `rule_ids` and
`severity_min` select them like the others, and their findings have the shape above (`location`,
`message`, `suggestion`, `fix`).

| Rule | Severity | Finds | `fix` |
|---|---|---|---|
| `MODEL_DUPLICATE_ACTIVE_RELATIONSHIP` | error | a second active relationship between two tables (either direction) | `relationship.set {name, active: false}` on the second |
| `MODEL_AMBIGUOUS_FILTER_PATH` | error | a table a filter reaches from another by two different paths of active relationships (the check `relationship.add` makes, once the duplicates above are set aside); `suggestion` names a relationship whose deactivation leaves one path | `relationship.set {name, active: false}` on it |
| `MODEL_RELATIONSHIP_KEY_TYPES` | warning | a relationship whose two columns have different data types; left out when the best-practice rule `RELATIONSHIP_COLUMNS_SAME_DATA_TYPE` was evaluated in the same run, which finds the same | none |
| `MODEL_SORT_BY_CYCLE` | error | a column sorted by itself, or a chain of sort-by columns coming back to its first column (one finding per cycle) | `column.set {table, name, sort_by_column: null}` |
| `MODEL_SORT_BY_SEVERAL_VALUES` | error | a sort-by column with more than one value for one value of the column it sorts, in the session's data (stored PBIX or `cache.abf` data, literal partitions; columns without data are not checked, columns over 1,000,000 rows make the rule `partial`). BIcraft's rule: a column is sorted by another only when each of its values has one sort value, the refusal `column.set` makes | `column.set {…, sort_by_column: null}` |
| `MODEL_STATIC_AND_DYNAMIC_FORMAT` | error | a measure with both a static and a dynamic format string (`measure.set` never makes one) | `measure.set {name, table, format_string_definition}` with its own dynamic expression, which clears the static one |
| `MODEL_VISIBLE_MEASURE_IN_HIDDEN_TABLE` | warning | a measure not marked hidden in a hidden table (it is hidden with its table) | none |
| `MODEL_RELATIONSHIP_ONE_SIDE_REPEATS` | error | a relationship whose one side has a value twice or a blank, in the session's data: a refresh in Power BI fails | none |
| `MODEL_RELATIONSHIP_WITHOUT_MATCH` | warning | a relationship whose two columns have no value in common, in the session's data | none |
| `MODEL_DAX_VALUE_NOT_IN_DATA` | warning | DAX (a measure, a calculated column, a role's filter) that compares a text column, alone or in `SELECTEDVALUE`, `MAX`, `MIN`, `VALUES` or `RELATED`, with a text it does not hold; `suggestion` is a near value | none |
| `MODEL_CALCULATED_DATA_SHOWN_TO_ROLES` | warning | a calculated table or column computed, directly or through measures, functions and other columns, from a table that a role filters, in a table that no filter of the role reaches: the role shows there what it hides elsewhere; `location` has `table`, `column?`, `roles` | none |
| `M_UNDEFINED_NAME` | error | a Power Query query naming a step, query or parameter that does not exist (the `m-undefined-name` diagnostics of `model.validate`); `location` has `query`, `name`, `line`, `column`, and `suggestion` a near step of the query or query of the model | none |
| `REPORT_DUPLICATE_PAGE_NAME` | error | two pages with one name, or one display name (case ignored) | for a display name, `page.rename {page, display_name}` to a free name (`Overview (2)`); none for a page name |
| `REPORT_DUPLICATE_VISUAL_NAME` | error | two visuals of a page with one name | none |
| `REPORT_VISUAL_OFF_PAGE` | warning | a visual (not in a group) sticking out of its page by more than 1 px, or wholly outside it | `visual.set_position` moving it inside the page (shrunk to the page when larger) |
| `REPORT_VISUAL_NO_SIZE` | warning | a visual whose width or height is not positive | none |

The three rules over the data read columns of up to 1,000,000 rows for at most 1.5 s in all; the columns left
are named in the rule's `reason`, its status then `partial`.

In the app, the Problems pane runs these rules after each edit (docs/dev/interface.md, "Problems pane").

## Where objects are used, and what is unused

`model.usage`, `model.unused` and `model.remove_unused` (MCP `model_usage`, `model_unused`,
`remove_unused`; CLI `bicraft-cli usage` and `bicraft-cli unused`) answer "where is this field used?" and
"what can go?" from the files alone, on any platform. They reuse the dependency logic of the
rename and remove commands (every DAX expression resolved by the same binder) and add everything
else that uses a model object.

**What counts as a usage.** Each usage is `{kind, ...}`:

| Source | Kinds |
|---|---|
| DAX in the model (an edge of the dependency graph) | the expression's kind: `measure`, `calculated column`, `calculated table` (field parameters through `NAMEOF`), `kpi target`/`status`/`trend`, `format string expression` (dynamic format strings), `detail rows expression`, `calculation item`, `calculation item format string`, selection expressions; `calculation group (measure named in a string)` for `SELECTEDMEASURENAME() = "…"` |
| Model structure | `relationship` (`active` says whether it is), `row filter` (RLS), `object-level security`, `hierarchy` (level), `sort by`, `variation` and `auto date/time table`, `key column`, `default label`, `aggregation` (`alternateOf`), `group by column`, `calculation group`, `user-defined function`, `M query` / `M expression` (queries naming other queries) |
| Metadata | `perspective`, `translation`, `linguistic schema` (Q&A) |
| Report (`report` is `open` or the extra report's file name) | `visual` (page, visual, visual type, role), `visual filter`, `page filter`, `report filter`, `drillthrough`, `tooltip page`, `bookmark`, `formatting` (conditional formatting and other field-driven properties), `sort`, `report measure` (report-level measures), `visual property` / `page property` / `report property` (anything else kept verbatim) |
| You | `allow-list` (`allow` patterns) |

A column or measure also needs its table, and a calculated table that names a whole table needs
all of its columns. An expression that does not parse is matched by name (`[Name]`, `'Table'`):
it can only keep more objects, never fewer (a warning says how many).

**`model.usage {object?, kind?, reports?, graph?}`.** With `object` (`Table[Column]`, `[Measure]`,
`'Table'`, an M expression name; `kind` disambiguates): `used`, `used_by_report`, `direct` (its own
usages and the expressions that reference it), `indirect` (the usages of everything that depends on
it, each with `through`, the chain of objects), `dependants` (transitive, with `depth`),
`depends_on`, `depends_on_all` and `graph {nodes, edges: [[from, to, kind]]}` (`from` needs `to`).
Without `object`: every object with `used`, `used_by_report` and its direct usages, plus the whole
graph (`graph: false` leaves it out; `kind` filters).

**`model.unused {reports?, allow?, kept?, keep_metadata?}`.** An object is used when it has a usage or a used
object needs it, transitively: a measure only an unused measure references is unused, and `why`
says so (`used only by unused objects: measure [Old Margin]`, `referenced nowhere`). Lists
`unused.measures`, `unused.columns`, `unused.tables` (calculated tables only, with what they
contain; their members are not listed again) and `unused.expressions` (shared M expressions no
table's query names, directly or through used expressions; M parameters, `IsParameterQuery`,
are kept since data sources, dynamic M parameters and refresh policies read them), `counts`, and `kept`: the objects no report uses
that a model rule keeps, with the `rules` and the first usage (`detail`) or the kept object that
needs them (`needed_by`). Conservative by design: relationship keys (inactive relationships too),
sort-by targets, RLS and OLS, hierarchy levels, key and default-label columns, aggregation
columns, calculation groups (and the measures they name), auto date/time tables, user-defined
functions, perspectives, translations, the Q&A linguistic schema and report-level measures keep
what they use. `allow` takes names or `*`/`?` patterns (`[KPI*]`, `Sales[Key]`, `'Scratch'`,
case-insensitive); patterns matching nothing are reported.

`keep_metadata: false` (CLI `--ignore-metadata`) stops perspectives, translations and the Q&A
linguistic schema from keeping objects: they name objects without using them, and a fully
translated model would otherwise list nothing. The default stays conservative. With it,
`model.remove_unused` drops the perspective and translation entries of what it removes.

**Several reports.** A semantic model is often shared by thin reports. The open file's report
is read, and `reports: [paths]` adds others (`.pbix`/`.pbit`, `.pbip`, a project folder or a
`<Name>.Report` folder; in server mode the paths follow the workspace rules); usages are the
union. The first warning always says how many reports were read and that reports not given may
still use what is listed. Without any report, report usage is unknown and the warning says so.

**`model.remove_unused {objects?, reports?, allow?, keep_metadata?, dry_run?, force?}`.** Removes everything
`model.unused` lists, or the `objects` named (each must still be unused under the same reports
and allow-list, else nothing is removed). It runs the mutations of `table.remove`,
`column.remove` and `measure.remove` as one model edit: one `edit.undo` step, all or nothing,
perspective and translation entries dropped with the objects, and `broken` lists any DAX that no
longer validates. Removing a subset that leaves an unused object behind which uses a removed one
is refused (it would break) unless `force`; so is removing an expression another expression left
behind names. `dry_run` returns the same result and leaves the
session untouched.

```text
$ bicraft-cli unused Sales.pbip
{"unused": {"measures": [{"kind": "measure", "table": "Sales", "name": "Old", "why": "used only by unused objects: measure [Older]"}, ...],
 "kept": [{"kind": "column", "table": "Product", "name": "SortOrder", "rules": ["sort by"], "detail": {...}}, ...],
 "warnings": ["report usage covers 1 report(s); a semantic model can serve other reports ..."]}
```

Performance: one pass parses each DAX expression once; on a generated model with 5,000 measures
and 200 visuals `model.unused` takes about 47 ms (release build, median of 5; `model.usage` of one object 33 ms, of every object 59 ms, a `remove_unused` dry run of 3,408 objects 156 ms).

## Column lineage

`model.lineage` (MCP `run_command`; the app's **Show lineage** in the menu of a field or measure
of the Data pane, of a column or measure in the model diagram, and of a visual) answers
"where does this number come from?" from the files alone: nothing is evaluated.

**`model.lineage {field? | measure? (table?) | table + column? | page + visual (field?), depth?}`.**
`field` is `Table[Column]`, `[Measure]` or `Sum(Table[Column])`; with `page` and `visual`, the
tree starts at the visual and has one branch per field bound to it (only `field` when given;
hierarchy levels and expressions are listed in `skipped`). `depth` is 1 to 64 (default 32).
Returns `{tree, nodes, truncated, depth}`; each node is `{kind, label?, children?, …}`:

| `kind` | What it is | Its children |
|---|---|---|
| `visual`, `field` | the visual (`page`, `visual`) and each bound field (`field`, `role`) | the field's object |
| `measure` | `table`, `name`, `expression` | the relationships its expression crosses, then the measures, columns and tables it reads, resolved by the DAX binder as renames resolve them |
| `column` | `table`, `name`, `calculated`, `expression` (calculated) | a calculated column: as a measure; an import column: its `query_column`; a calculated table's column: the table |
| `table` | `name`, `calculated` (a table read as a whole, `COUNTROWS(Sales)`) | a calculated table: what its DAX reads; an import table: its `query` with `sources` |
| `relationship` | `function` (`RELATED`, `RELATEDTABLE`, `USERELATIONSHIP`, `CROSSFILTER`), `from`, `to` (`Table[Column]`), `active` | none. For `RELATED`, the shortest path of active relationships from the expression's tables to the column's table |
| `query_column` | `query`, `column` (its name in the query's result), `step?`, `steps: [{step, function, action, from, to, detail}]` (from the source to the result; `action` is `renamed`, `type`, `transformed`, `replaced`, `duplicated`, `expanded`, `merged`, `navigated`, `promoted_headers` or `touched`: the step names the column) | where the column starts: a `source`, another query's `query_column` (a reference, or the query an expanded merge joined), a `computed` column, or `unknown` |
| `computed` | `step`, `function` (`Table.AddColumn`, `Table.Group`, …), `expression`, `reads` | the `query_column` of each column it reads, at the step before |
| `source` | `query`, `step`, `column` (its name in the source: a CSV header, a database column), `sources: [{label, function}]` (the source calls of that step, labelled as `query.dependencies` labels them; empty for entered data) | none |
| `unknown` | `reason`, `step?` | none: what the M text does not show (an append, a join, a custom function, a step that does not parse, an expression that does not parse) |

The walk through the M steps is best effort and says so: it follows renames, type changes,
added, duplicated, split, combined and grouped columns, unpivots, expanded merges, references
and navigation (`Source{[Schema="dbo", Item="Sales"]}[Data]`, kept as the hop's `detail`), and
stops with a reason at anything else. A data column's query name is its `sourceColumn`.

The answer is bounded and acyclic: each object is expanded once (`repeated: true` where it is met
again), an object met again on its own path is marked `cycle: true` (measures that read each
other, queries that reference each other), and `truncated: true` marks the depth limit or the
2,000-node limit. The app draws the tree as an indented list, each node a collapsing line
reached with Tab, with **Copy as text**.

```text
$ bicraft-cli run --open Sales.pbip --cmd 'model.lineage={"field":"[Total Net]"}'
{"tree": {"kind": "measure", "label": "[Total Net]", "expression": "SUM(Sales[Net])", "children": [
  {"kind": "column", "label": "Sales[Net]", "calculated": true, "children": [
    {"kind": "column", "label": "Sales[Amount]", "calculated": false, "children": [
      {"kind": "query_column", "query": "Sales", "column": "Amount",
       "steps": [{"step": "Promoted", "action": "promoted_headers", …},
                 {"step": "Renamed", "action": "renamed", "from": "amt", "to": "Amount", …}],
       "children": [{"kind": "source", "step": "Source", "column": "amt",
                     "sources": [{"label": "File.Contents: sales.csv", "function": "File.Contents"}]}]}]}]}]},
 "nodes": 5, "truncated": false, "depth": 32}
```

## Model documentation

`model.document` (MCP `run_command`; the app's **File › Export › Document the model**, also the
command palette) writes a data dictionary of the open model, unsaved edits included. It is
read-only: the model and the report do not change.

**`model.document {format?, out?, split?, include_usage?, include_hidden?, m_source?, reports?}`.**
`format` is `markdown`, `html` or `xlsx` (default: from the extension of `out`, else Markdown).
Without `out` nothing is written and the answer carries the file (`name`, `media_type`, `data` in
base64, at most 64 MB), so a reader of a server workspace may run it. `split` (Markdown only,
needs `out`) writes a folder: `index.md` (the model, the tables' summary with links,
relationships, roles, perspectives, translations, shared queries) and `tables/NNN-name.md`, one
per table.

| Object | What the document says |
|---|---|
| Table | description, kind (data, calculated, calculation group), storage mode, row count when the stored data gives one (as `model.storage_stats` reads it; else `unknown`), hidden, data category, each partition's Power Query (M) or DAX |
| Column | kind, data type, format string, display folder, hidden, sort-by column, data category, description, a calculated column's DAX |
| Measure | DAX, format string, dynamic format string, display folder, hidden, description |
| Hierarchy | levels (and their columns), display folder, hidden, description |
| Calculation group | precedence, items with their DAX and format string expressions |
| Relationship | from, to, cardinality (`many-to-one`, …), cross-filter direction, active, name |
| Role | permission, row filters by table; members are counted, never named |
| Perspective | its tables, columns, measures and hierarchies |
| Translation | culture, object, property (caption, description, display folder), value |
| Shared query or parameter | kind, M text, description |

With `include_usage` (default true), each table, column, measure and shared query lists where it
is used, from the same analysis as `model.usage` (no second implementation): visuals (page,
visual, type, role), filters at every level, drillthrough and tooltip pages, bookmarks,
conditional formatting, sort, other DAX (measures, calculated columns and tables, calculation
items), row filters and object-level security, relationships, hierarchies, sort-by columns, M
queries, perspectives and translations; at most 100 per object, then the count. Report usage
covers the open file's report and those of `reports` (other files or `.Report` folders bound to
the model, as `model.usage` takes them), whose usages name their file; the answer's `warnings` say
how many were read.

`include_hidden: false` leaves hidden tables, columns, measures and hierarchies out.
`m_source` is `full` (default), `redact` (of each query its shape alone: the library's functions and the names of
the model's objects, every other name, text and number replaced and no comment; elsewhere the connection
strings, credentials, servers, databases, paths and URLs that are recognised are replaced, and the rest of the formulas and
descriptions stays as written, which the document says; [formats/import-sources.md](../formats/import-sources.md#fileredact);
the session is not changed) or `omit` (the Power Query text is left out; DAX stays).

The formats: Markdown with explicit anchors and a contents list; one HTML file with BIcraft's own
style (light and dark from the reader's system setting, contrast of at least 4.5:1), a contents
column and a search box that hides what does not match, run by a few lines of inline script: the
page loads no script, style, font or image from anywhere; an XLSX workbook with the sheets Model,
Tables, Columns, Measures, Relationships, Hierarchies, Roles, Calculation groups, Perspectives,
Translations and Queries (a bold, frozen header row, text as inline strings, a "Used by" column).
The output is deterministic: objects in the model's order, `\n` line endings, no time, path or
user name, a ZIP with fixed timestamps; the same model gives the same bytes on Windows, Linux and
macOS. Long texts are cut (100,000 characters, 32,000 in a workbook cell) with the number left
out said. Returns `{format, split, include_usage, include_hidden, m_source, counts: {tables,
columns, measures, hierarchies, calculation_groups, relationships, roles, perspectives,
translations, expressions}, bytes, path?, files?, warnings}`.

```text
$ bicraft-cli run --open Sales.pbip --cmd 'model.document={"out":"Sales model.html"}'
{"format": "html", "counts": {"tables": …, "columns": …, "measures": …, …}, "bytes": …,
 "path": "Sales model.html", "warnings": ["report usage covers 1 report(s); …"]}
```

## Importing objects from another file

`objects.import` (MCP `import_objects`, CLI `bicraft-cli import SOURCE TARGET`) copies objects from
another file into the open one. The source can be any file `file.open` reads (PBIX, PBIT, PBIP,
model.bim, or a `.vpax`, `.pbids`, `.pqt`… it reads into a new model); it is opened read-only in a private
session and never saved. The whole import is one
command, so one `edit.undo` step, and nothing changes when it is refused.

**What can be selected.** Each parameter takes a list of names or `*` / `?` patterns
(case-insensitive); a selector that matches nothing is an error.

| Parameter | Objects |
|---|---|
| `measures` | `Name`, `[Name]`, `Table[Name]`, `Sales[*]` |
| `tables` | Tables with their columns, measures, hierarchies, partitions (M or DAX), calculated tables |
| `columns` | Calculated columns `Table[Column]`, added to the target's table of that name |
| `calculation_groups` | Calculation group tables |
| `functions` | User-defined DAX functions |
| `expressions` | Shared M expressions and parameters |
| `roles` | Security roles (permissions on tables the target lacks are dropped with a warning) |
| `pages` | Report pages with their visuals (name or display name) |
| `visuals` | Single visuals, `"Page/visual"` or `{page, visual}`, added to `target_page`; a group comes with its members and a member with its groups |
| `bookmarks` | Bookmarks (name or display name) |
| `theme` | `true`: the source's custom theme (installed like `theme.set`) |

`relationships` (default `true`) adds the source's relationships that touch an imported table
when both columns exist in the result and the target has no relationship between the same
columns. A relationship that would make a second active path between two tables is imported
inactive, with a warning; one whose name is taken gets a new GUID.

**Dependencies.** With `include_dependencies` (default `true`) the import also takes what the
selection uses and the target lacks, by name: measures a measure references, the tables of the
columns it uses (a data column only comes with its table), calculated columns, user-defined
functions it calls, the shared M expressions and M tables a query references, the local date
tables of auto date/time columns, and the measures and columns the fields of imported visuals,
filters and bookmarks use. `dependencies` lists each one with `required_by` and `from: "source"`
(imported) or `from: "target"` (the target's object of that name is used). The closure stops
on cycles. Measures and columns of an imported table come with it.

**Conflicts.** An object conflicts when the target has one of the same name (tables and shared
expressions share one name space; measure names are unique in the model and differ from the
columns of their table; pages and bookmarks by display name; the theme when the target has a
custom theme). `on_conflict`:

- `fail` (default): nothing is imported; `conflicts` lists every clash.
- `skip`: the target keeps its object; imported objects that use the name use the target's.
- `replace`: the target's object is removed and the source's takes its place (a table keeps its
  position; target relationships whose columns are gone are removed, with a warning).
- `rename`: the source object is renamed `Name (imported)` (`rename_suffix`, then `… 2`, `… 3`)
  in the private copy with the rename commands, so every DAX expression and visual binding of
  the imported set follows the new name, as with `table.rename` / `measure.rename`.

Dependencies follow the same rule only when they are imported; one the target already has is
not a conflict. `into_table` puts the imported measures into that target table; `Table[Measure]`
references follow. Page, visual and bookmark ids that the target already uses get new ids, and
bookmarks follow their pages. Lineage tags the target already has are regenerated
(`lineage_tags_regenerated`). Registered images the imported pages and visuals show are copied;
one whose name the target uses for another file gets a new name (`logo_2.png`).

**Checks.** `broken` lists the DAX expressions that would not validate in the result (imported
or the target's own, as `measure.remove` reports them) and `broken_fields` the field references
of imported pages, visuals and bookmarks that do not resolve in the target model (a report-level
measure must exist in the target report). Either refuses the import unless `allow_broken`, which
imports anyway and turns them into warnings. `dry_run: true` returns the same plan with
`would_apply` and `errors` and changes nothing.

Result: `{objects: [{kind, name, table?, action: added|replaced|renamed|skipped, reason:
selected|dependency|with its table, required_by?, source_name?, into_table?}], dependencies,
relationships, conflicts, lineage_tags_regenerated, broken, broken_fields, warnings, applied,
would_apply?, errors?, source_read?}` (`source_read`: what the reader of a `.vpax`, `.pbids`, `.pqt`…
remarked and left out).

Not copied: the source's perspectives and translations, custom visual packages, report-level
measures, and M references to a table renamed by `rename` (M is not rewritten, as with
`table.rename`).

**Applying a template report.** Import its pages and its theme into the report to restyle:

```text
$ bicraft-cli import Template.pbip Sales.pbip --page "*" --theme --on-conflict rename
added     page Overview
added     measure Sales[Margin] (used by page `Overview`)
added     theme Corporate
saved Sales.pbip
```

**CLI.** `bicraft-cli import SOURCE TARGET` opens TARGET, runs the import and saves TARGET with
`file.save` (a PBIX keeps `<name>.bak` unless `--no-backup`); `--dry-run` writes nothing. Flags:
`--measure`, `--table`, `--column`, `--calculation-group`, `--function`, `--expression`,
`--role`, `--page`, `--visual PAGE/VISUAL`, `--bookmark` (each repeatable), `--target-page`,
`--theme`, `--on-conflict`, `--rename-suffix`, `--into-table`, `--no-dependencies`,
`--no-relationships`, `--allow-broken`, `--json` (the full result instead of one line per
object). Exit 0 on success, 1 when the import is refused (or a dry run would be), 2 for usage
errors and unreadable files.

In server mode `source` is resolved under the workspace root like every other path.

## Editing rules

- **Names** are matched case-insensitively, like DAX. Table names are unique in the model, column
  names in their table, and measure names in the whole model; a measure cannot share its name with a
  column of its table.
- **DAX is validated before an edit is applied**: measures, calculated columns, calculated tables
  and row filters are bound against the model *as it will be after the edit*. Invalid DAX rejects
  the edit and the error lists each diagnostic (`line:column: message [code]`). Pass
  `"force": true` to apply it anyway; the diagnostics then come back in `warnings`.
- **Renames rewrite DAX, like Power BI Desktop.** `table.rename` and the renames of `column.set` /
  `column.rename` and `measure.set` / `measure.rename` rewrite every DAX expression that references
  the object: measures, calculated columns, calculated tables (field parameters' `NAMEOF` too), row
  filters, KPI target/status/trend expressions, dynamic format strings, detail rows expressions,
  calculation items and selection expressions, the bodies of user-defined functions (`functions`,
  whose parameters shadow tables like variables), and report-level measures (whose entity follows
  a table rename). `measure.move` rewrites the `Table` of `Table[Measure]` references the same way. Only real references change, resolved like the validator does (row contexts,
  variables, columns of the same name in other tables); strings, comments, whitespace and the
  casing of everything else keep their bytes. A renamed table keeps the quoting of each reference
  (`Sales[x]` → `'Fact'[x]`, `Sales[x]` → `Fact[x]`) and is quoted where it must be (spaces,
  non-ASCII, a reserved word such as `Date` or `Item`, or a variable of that name in scope).
  `dax_rewritten` lists the rewritten expressions `{kind, table, name, measure?, references}`;
  `dax_not_rewritten` those that mention the old name but do not parse (left as they are).
  `"update_dax": false` opts out. M (Power Query) expressions are never rewritten: Desktop does not
  rewrite them either. Visual calculations name the visual's fields by `nativeQueryRef`, which a
  rename keeps, so they need no rewrite.
- **Renames follow name-keyed metadata.** Whatever `update_dax` says, renames and `measure.move`
  also update perspectives (table, column and measure members), culture translations, linguistic
  metadata bindings (`ConceptualEntity` / `ConceptualProperty`), calculated table columns'
  `sourceColumn` (`Sales[Amount]` for a column of `= Sales`), column properties that name a table
  or column (`variations`, `alternateOf`, grouping columns), the definition of groups and bins, the columns a
  role hides (`columnPermissions`) and calendars; `metadata_updated`
  lists them (`{kind, name | culture | table, …}`). A moved measure's perspective and translation
  entries move to the new table's entry.
- **Removals are refused while DAX uses the object.** `table.remove`, `column.remove` and
  `measure.remove` fail with the list of expressions that reference it (for a table: its columns and
  measures too; the table's own expressions go with it), including report-level measures. With
  `"force": true` the object is removed, the expressions are left as they are, and the result lists
  them in `used_by`.
- **`broken`**: renames, removals and moves return the expressions that validated before the edit
  and no longer do, with their diagnostics. Fix them with `set_measure` / `column.set`.
- **`*.set` tools** change only the properties they are given. A string property set to `null` or
  `""` is cleared.
- **Unknown parameters are errors**, so a misspelt property is reported instead of ignored.
- The result of an edit of the model has `warnings` (strings) and, where DAX can be validated,
  `diagnostics` (per expression).
- Edits only change the in-memory model. `inspect_file` reports `dirty: true` until a save.
- New tables, columns and measures get a `lineageTag`; relationships get a GUID name. New
  tables, columns and shared expressions also get the annotations and default format strings
  Power BI Desktop gives the objects it creates (`SummarizationSetBy`, `PBI_FormatHint`,
  `UnderlyingDateTimeDataType`, `PBI_ResultType`, …; list in
  [formats/tmdl.md](../formats/tmdl.md)). A `dateTime` column's defaults (`Long Date` +
  `UnderlyingDateTimeDataType = Date`, `Long Time` + `Time`, `General Date`) follow the type
  the table's M query declares for its source column, read from the query text (typed
  `#table`, `Table.TransformColumnTypes`, typed `Table.AddColumn`). `*.set` commands never add
  them, except that `column.set` changing a data column's `data_type` swaps a default format
  string for the new type's and moves `UnderlyingDateTimeDataType` along, as Desktop does.

### Model properties

Properties Power BI Desktop keeps on measures, columns and the model. They are written to
TMSL (`model.bim`, PBIT), TMDL and the PBIX metadata; each command is one undo step and
all-or-nothing (a `measure.add` whose format string is refused adds no measure).

- **Dynamic format strings.** `format_string_definition` on `measure.add` / `measure.set` is a DAX
  expression returning the format string (`IF([Total] > 1000, "#,0,K", "#,0")`), validated like a
  measure of the same table (`force` applies invalid DAX). It is stored as TMSL
  `formatStringDefinition.expression`. The engine refuses a measure with both a static and a
  dynamic format string, so, as TOM, Tabular Editor and Desktop do, setting the dynamic one
  clears the static `format_string` (a warning names it) and keeps no copy. `null` removes the
  dynamic one and leaves the measure with no format string, unless `format_string` is passed in
  the same call (`{"format_string_definition": null, "format_string": "0.0"}`). `format_string`
  alone on a measure that keeps its dynamic format string is refused. Existing annotations of the
  measure are left as they are.
- **Sort by column.** `sort_by_column` names a column of the same table (`null` clears it). Refused
  when the sort column has more than one value for one value of the column (texts compare
  case-insensitively, like the engine), checked on the stored data (PBIX `DataModel`, PBIP
  `cache.abf`) or the table's literal partitions; without data (calculated columns, connectors)
  it is a warning. Also refused: sorting a column by itself, a sort cycle, a sort column calculated
  from the column, and a sort column without attribute hierarchy. `force` applies the data
  refusal anyway.
- **`is_available_in_mdx: false`** (no attribute hierarchy) is refused, as the engine refuses it,
  while the column is a sort-by column or a hierarchy level; a sorted column, a relationship key
  or a variation's default column only warn (the engine accepts them). On a PBIX it is written
  for new columns; changing it on a column already stored in the `DataModel` is refused at save
  (the attribute hierarchy is part of the VertiPaq data), so save such an edit as a PBIP or PBIT.
  **`is_key: true`**: one key column per table, with unique non-blank values when there is data;
  on a PBIX the row-number column stops being the key (the engine refuses two).
- **`data_category`**: `Address`, `Place`, `City`, `County`, `StateOrProvince`, `PostalCode`,
  `Country`, `Continent`, `Latitude`, `Longitude`, `WebUrl`, `ImageUrl`, `Barcode` (case and spaces
  ignored, `Uncategorized` or `null` clears); other values are kept with a warning. Measures take
  it too (`measure.add` / `measure.set`, TMSL `dataCategory`, Desktop's Measure tools › Data
  category; the Properties pane's Data category list): `ImageUrl` makes tables and matrices draw
  the measure's `data:` URL as an image ([formats/value-styles.md](../formats/value-styles.md)).
- **Annotations** (`*.set_annotation`): free-form name/value pairs. Names starting with `PBI_` or
  `__PBI_` are Desktop's own and come with a warning.
- **`model.set`**: `culture` (e.g. `fr-FR`), `discourage_implicit_measures`,
  `source_query_culture` (`null` clears). A PBIX with data refuses a culture change on save (its
  stored text is collated for the old culture). `auto_date_time` (File › Options › Data load)
  writes `__PBI_TimeIntelligenceEnabled` and applies it: on, each date column of an import table
  that is not the many side of a relationship and has no variation gets a hidden
  `LocalDateTable_<guid>`, its `datePartOnly` relationship and a default variation (`added`), and
  while it stays on every later edit or `table.import` gives a new date column its own; off
  removes every auto date table, its relationships and the variations pointing to it
  (`removed`), refused while DAX uses one unless `force`
  ([formats/dax-functions.md](../formats/dax-functions.md#auto-datetime-applied-g106)).
  `relationship_import`, `relationship_refresh` and `autodetect_relationships` (Data load's
  relationship options) set the editor settings a PBIP keeps in `.pbi/editorSettings.json` (a
  PBIX in its `Settings` part), the two from the sources applied by `model.refresh` on a project
  or a PBIX (on a PBIX, changed and not yet saved, they are applied by the next refresh without
  refusing it for unsaved edits, and stay unsaved until `file.save`), Autodetect by the loads:
  `relationship_import` makes the sources' foreign keys among the tables it loads for the first
  time relationships, `relationship_refresh` makes later refreshes update or delete the ones
  imported so (`source_relationships`), `autodetect_relationships` (on unless a file sets it
  off) makes `source.load` and `query.apply` add the relationships Autodetect finds for the tables
  they add (`autodetected`), never a refresh, as Desktop 2.160.1233.0 does.
  `parallel_loading` (0 for BIcraft's default, 1 for one table at a time, up to 64) is how many
  import tables a refresh loads at once, kept in the model's `maxParallelismPerRefresh`;
  1 also turns `parallelQueryLoading` off in the editor settings (a PBIX's
  `ReportSettings.IsParallelQueryLoadingEnabled`), as Desktop writes "One"
  ([formats/pbip.md](../formats/pbip.md#editor-settings-pbieditorsettingsjson-g106)).
- **Date variations.** Desktop's auto date/time gives each date column a variation that points
  through a relationship to a hidden `LocalDateTable_<guid>`. `column.remove_variation` removes a
  column's variations, their relationships and the auto date tables no other variation uses,
  like turning auto date/time off for that column; refused while DAX uses such a table unless
  `force`. `table.remove` of a table that variations point to removes those variations first
  (`removed_variations`): a variation without its relationship does not load. `column.remove` of
  a date column also removes its auto date table (`removed_tables`) unless DAX uses it. Visuals
  bound to a removed date hierarchy show up in `report.validate`.

### Power Query sources

BIcraft runs a table's M query itself (no Desktop, no gateway) when it needs the table's rows:
`table.import {m}`, a PBIX save of a new or replaced import table, and the viewer's preview of a
table that has no stored data. The evaluator and what it supports are described in
[formats/data-sources.md](../formats/data-sources.md); connectors (`Sql.Database`, `Web.Contents`, …)
are refused with the reason unless the command takes `allow_connectors` and the call names them
(the families: *Refreshing data with BIcraft*). A PBIX save takes none.

- **Culture and shared queries.** The query runs with the model's `sourceQueryCulture` (else
  `culture`), and can name the model's other queries and parameters (`expressions`) and other
  tables' queries.
- **Files: `data_root`, opt-in.** `File.Contents` (for `Csv.Document`, `Json.Document`,
  `Excel.Workbook`) reads only under the session's data root, and there is none by default. Pass
  `data_root: "<folder>"` to `file.open`, `file.save`, `file.save_as`, `table.import` or
  `table.set_data` (or `bicraft-cli view PATH --data-root DIR`). It stays set for the session;
  `file.open` without it resets it, and `null` clears it. A query that needs files without a root
  fails with an error that says so. `inspect_file` shows the current root.
- **Large CSV files.** `Csv.Document(File.Contents(…))` followed by `Table.PromoteHeaders` and
  `Table.TransformColumnTypes` (the query Desktop writes for a CSV file) is streamed and parsed
  on all cores, with the evaluator's results: no 256 MiB file cap, only a memory budget that
  refuses a load cleanly ([formats/data-sources.md](../formats/data-sources.md), *Fast CSV
  loading*). `table.import {csv}` keeps its 256 MiB cap, because its data is written into the
  model as an M `#table` literal; load a larger file with `m`.
  Any other steps over large CSV or Parquet files, folders of files, queries put together, merges and groups are read a piece at a time, their tables not held
  (*Tables read in pieces* there); an error in one file of several names it.
- **Text as Analysis Services stores it.** Imported text loses the control characters XML does
  not allow and its trailing spaces, tabs and line breaks; values equal for the engine are stored
  once, spelled as the first one (en-US: ASCII case variants; other cultures: case variants per
  the collation). The structural save and the viewer's DAX results follow these rules, so
  `DISTINCTCOUNT` over `a`, `A ` is 1, as in Desktop.

### Get data

What Home › Get data and Home › Enter data do in the app, as commands (`run_command`):

- **`source.navigate {path, kind?, delimiter?, encoding?, culture?, data_root?, detect_types?}`** (read): lists the
  items of a local workbook (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`: its sheets, tables and named
  ranges), text/CSV file, JSON file, XML file, Parquet file, PDF file, Access database, SQLite
  database, DuckDB database or folder (`kind`: `excel`, `csv`, `json`, `xml`, `parquet`, `pdf`,
  `access`, `sqlite`, `duckdb`, `folder`, else from the extension; `pdf` lists the pages and the tables
  found in them, [formats/pdf.md](../formats/pdf.md); `access` lists the tables and saved
  queries of a `.accdb` or `.mdb` file, [formats/access.md](../formats/access.md) "Get data";
  `sqlite` the tables and views of a `.db`, `.sqlite`, `.sqlite3` or `.db3` file through
  `Odbc.DataSource` with a SQLite driver, [formats/sqlite.md](../formats/sqlite.md) "As a data
  source"; `duckdb` each schema's tables and views of a `.duckdb` or `.ddb` file (or another
  extension with the kind) through `Odbc.DataSource` with DuckDB's driver,
  [formats/duckdb.md](../formats/duckdb.md) "As a data source") with the M query of each:
  `{kind, path, data_root, items: [{name, kind, m, hidden, error?, warnings?}], truncated}`. `culture` is how the
  source writes its numbers and dates (`de-DE`; default the model's query culture), `encoding` a text file's code
  page or charset name. **Read `warnings`**: a text file's values that read otherwise in another culture
  (`05/01/2026`, `1.234`), are left blank, or seem of another encoding
  ([formats/data-sources.md](../formats/data-sources.md#text-files-of-other-countries-g530-2026-12-24)). The query
  reads files only under `data_root`: the one given, else the session's root when the path is
  under it, else the file's folder (the folder itself for `folder`). In server mode the paths
  resolve under the workspace, as `file.open`'s do. Preview an item with
  `query.preview {expression: m, data_root}`.
- **`source.navigate {kind: "sqlserver", server, database, query?}`** (read without `server`
  only, so refused to readers): the user tables and views of a SQL Server database
  (`name` `schema.item`, `kind` `Table` or `View`), or one item `Query1` for a SQL statement,
  each with its `Sql.Database` query, and `allow_connectors: ["sqlserver"]` to pass to
  `query.preview` and `source.load`. Needs network access (refused in server mode without it).
  [formats/tds.md](../formats/tds.md) describes the connector. The other databases and services
  (`postgresql`, `mysql`, `oracle`, `snowflake`, `databricks`, `bigquery`, `salesforce`, …) each have
  their `kind`: *Refreshing data with BIcraft* says what each takes, `bicraft-cli describe
  source.navigate` lists them all.
- **`source.navigate {kind: "web", url, delimiter?, encoding?, culture?, detect_types?}`** and **`{kind: "odata",
  url}`** (refused to readers): a JSON document or delimited text at an http(s) URL, read once
  through `Web.Contents` (an HTML page is refused), or the entity sets of an OData feed, each with
  its `OData.Feed(url, null, [Implementation="2.0"]){[Name, Signature="table"]}[Data]` query;
  the answer's `allow_connectors` (`["web"]` or `["odata"]`) goes to `query.preview`,
  `source.load` and `model.refresh`. Uses the credential stored for the URL, if any; needs network
  access. [formats/odata.md](../formats/odata.md) describes both connectors.
- **`source.navigate {kind: "sharepoint_folder", url}`** and **`{kind: "sharepoint_list", url}`**
  (refused to readers): the files of a SharePoint site as a folder (`SharePoint.Files(url,
  [ApiVersion = 15])`, `Combine` and `Load` items), or its lists that are not hidden, each with
  its `SharePoint.Tables(url, [Implementation = "2.0", ViewMode = "All"])` query; the answer's
  `allow_connectors` is `["sharepoint"]`. Needs a bearer token for the site
  (`source.credentials`) and network access. [formats/sharepoint.md](../formats/sharepoint.md).
- **`source.navigate {kind: "hdfs", url}`** (refused to readers): the files of a Hadoop folder and
  its subfolders through the name node's WebHDFS REST API (`url`: `http[s]://host:port/folder`), as
  a folder (`Hdfs.Files(url)`, `Combine` and `Load` items); the answer's `allow_connectors` is
  `["hdfs"]`. Anonymous, or the credential `source.credentials {kind: "web"}` stored for the URL;
  no Kerberos; needs network access. [formats/hdfs.md](../formats/hdfs.md).
- **`source.navigate {kind: "googlesheets", url}`** (refused to readers): the sheets of a Google
  Sheets spreadsheet, exported as a workbook and listed as an Excel workbook's (kind `Sheet`, each
  `GoogleSheets.Contents(url){[Item=…,Kind="Sheet"]}[Data]` with headers promoted and types
  detected); the answer's `allow_connectors` is `["googlesheets"]`. Needs the token
  `source.credentials {kind: "googlesheets"}` holds (else `BICRAFT_GOOGLE_SHEETS_TOKEN`) and
  network access. [formats/google-sheets.md](../formats/google-sheets.md).
- **`source.navigate {kind: "googleanalytics", property?, dimensions?, measures?}`** (refused to
  readers): without `property`, every property of the accounts the token reaches (`Account ›
  Property`, kind `Cube`, with `account`, `property` and an `error` saying a property needs its
  fields); with `property`, its `fields` (dimensions and measures: `id`, `name`, `folder`, `kind`,
  `type`) and one item per field; with `dimensions` and `measures` (API names, at most 64 each),
  one `Table` item, the report's `Cube.Transform`. The answer's `allow_connectors` is
  `["googleanalytics"]`. Needs the token `source.credentials {kind: "googleanalytics"}` holds (else
  `BICRAFT_GOOGLE_ANALYTICS_TOKEN`) and network access.
  [formats/google-analytics.md](../formats/google-analytics.md).
- **`source.navigate {kind: "smartsheet", region?, within?}`** (refused to readers): without
  `within`, the workspaces (kind `Workspace`, each with the `within` that lists it), then every
  sheet (`Sheets › name`) and every report (`Reports › name`) with its `m`; with `within` (the ids
  from the root to a workspace or folder), that container's folders, sheets and reports. Each
  sheet's or report's `m` is `SmartsheetGlobal.Contents(region)` then each level by `Id`. The
  answer's `allow_connectors` is `["smartsheet"]`. Needs the token `source.credentials {kind:
  "smartsheet"}` holds (else `BICRAFT_SMARTSHEET_TOKEN`) and network access.
  [formats/smartsheet.md](../formats/smartsheet.md).
- **`source.navigate {path: "….pbids", connection?}`** (read): the Navigator of a Power BI data
  source file's connection (1-based, default 1), as Desktop opens one: a local file or folder is
  listed as above (with `pbids: {path, connection, connections, protocol}`); a database or a URL
  is not contacted, the answer is `{kind: "pbids", navigate, items: [], connect}` where `navigate`
  holds the `source.navigate` parameters to run once credentials are set. A protocol without a
  Navigator is an error ([formats/import-sources.md](../formats/import-sources.md#pbids-power-bi-data-source-file)).
- **`source.credentials {server, user, password?, authentication?, clear?}`**: a SQL Server
  login for the session, kept in memory only (never in a file, the recovery journal, an answer
  or a log), else `BICRAFT_SQLSERVER_USER` / `BICRAFT_SQLSERVER_PASSWORD`. `clear: true` forgets
  it. `authentication: "windows"` logs in with Windows authentication (NTLM): as the
  signed-in Windows user without `user` (Windows only), or as `user` (`DOMAIN\user` or
  `user@domain`) with `password`, on any system; the answer gives `authentication`. Denied in server mode.
  [sign-in.md](../dev/sign-in.md).
- **`source.credentials {kind?: "web", url, authentication, user?, password?, key?, header?,
  token?, clear?}`**: a credential for the http(s) sources under `url` (Web, OData feed,
  SharePoint; the longest stored prefix wins; `kind` defaults to `web` when `url`, `key`,
  `header` or `token` is given), in session memory only. `authentication`: `anonymous`,
  `basic` (`user`, `password`), `key` (Web API: the query parameter named by `ApiKeyName`, or
  the header `header`), `bearer` or `organizational` (`token`, an access token obtained
  elsewhere, or see `source.sign_in`); `windows` is refused. Never followed to another origin
  on a redirect. The other connectors' credentials have a `kind` each (*Refreshing data with BIcraft*).
- **`source.sign_in {kind?, server | account | url, flow?, client_id?, tenant?, authority?, scope?,
  remember?, wait?, redirect_port?}`**: signs in to a SQL Server (`FEDAUTH` access token), the http(s)
  sources under `url` (bearer token) or a source of another `kind` (`kusto`, `analysisservices`,
  `azurestorage`, `resourcegraph`, `salesforce`, `starburst`, `bigquery`, `fhir`) with an organizational
  account of Microsoft Entra ID, OAuth 2.0 for
  a public client: `flow: "browser"` (default; authorization code with PKCE and a loopback
  redirect, the answer's `authorize_url` is the page to open) or `"device"` (the answer's
  `user_code` and `verification_uri`). `client_id` (else `BICRAFT_SIGNIN_CLIENT_ID`) is the
  application the organization registered; `tenant` (else `BICRAFT_SIGNIN_TENANT`, default
  `organizations`), `authority` (else `BICRAFT_SIGNIN_AUTHORITY`, default
  `https://login.microsoftonline.com`), `scope` (default: the source's `.default`). The flow runs
  in the background (`source.settings` shows its state); `wait` (seconds, at most 600) blocks
  until it ends. Answer: `{kind, source, flow, remember, state, authorize_url?, user_code?,
  verification_uri?, message?, account?, expires_in?, error?, not_remembered?}`, never a token. Access
  tokens stay in memory and are
  renewed with the refresh token; with `remember` (default true) the refresh token is kept in
  the Windows Credential Manager (an owner-only file elsewhere). Clears the source's
  `source.credentials`. Denied in server mode, refused to readers, not journaled.
  [sign-in.md](../dev/sign-in.md).
- **`source.sign_out {kind?, server | account | url}`**: forgets the source's sign-in in the session and
  the store: `{kind, source, signed_out, forgotten}`. Denied in server mode.
- **`source.proxy {mode?, address?, except?, user?, password?, remember?}`**: the proxy web requests go through, in this
  program and, with `remember` (the default), in the next sessions and the command line; without parameters, what is
  followed now, never the password ([proxy.md](../dev/proxy.md)). Not available on a server.
- **`source.privacy {kind, source, level?, clear?}`**: sets a data source's privacy level (`none`,
  `public`, `organizational`, `private`): the user's, kept by the session, never written in or
  read from the file (the desktop app keeps the levels in its settings and sets them again in
  each session); not journaled. A URL's or a folder's level covers what is below it;
  `clear: true` forgets it. Every M evaluation of the model runs the privacy firewall: a request
  that may carry the data of a source without a level to another source, an organizational
  source's data to a public source or one without a level, or a private source's data to any
  other source, is not sent, and the evaluation fails with a `Formula.Firewall` error naming the
  query and the step (for a source without a level, the sources to set and how).
- **`source.firewall {ignore_privacy_levels}`**: the per-file option (File › Options and
  settings › Privacy), saved as the model's `dataAccessOptions.fastCombine` (one undo step).
  Running it is the user's confirmation: `true` combines sources without the firewall in this
  session. The option found in an opened file does not apply until it is confirmed; opening a
  file or starting a new model forgets the confirmation.
- **`source.settings {}`** (read): the model's data sources (literal URL, server and path
  arguments of its connector calls) and the stored ones: `{sources: [{kind, source, key,
  functions, credential, privacy, applies, applies_from, sign_in?}], firewall,
  ignore_privacy_levels, file_ignores_privacy_levels, note?}`; `credential` is the kind stored (`basic`, `key`, `bearer`, `database`,
  `windows`, `organizational` when signed in, …), never the secret; `privacy` the source's own
  level, `applies` the one the firewall uses (from `applies_from` when a parent URL or folder sets
  it); `sign_in` is `{flow, state, account?, user_code?, verification_uri?, error?, …}` for a
  source signed in or signing in; `firewall` whether it runs (unless the levels are ignored),
  `ignore_privacy_levels` whether they are (the file asks and the user confirmed it),
  `file_ignores_privacy_levels` whether the file asks, `note` what to do when it asks and the
  user has not confirmed it.
  [formats/data-sources.md](../formats/data-sources.md) *Privacy levels and the firewall*.
- **`source.load {tables: [{name, m}], data_root?, allow_connectors?}`**: imports 1 to 100 items
  as import tables in one undo step; if one fails, none is kept and the error names it. With
  `allow_connectors`, a connector's table gets its columns from the source (no rows: run
  `model.refresh` with the same list for them).
- **`table.enter_data {name, columns, rows, culture?, replace?, hidden?, description?}`**: a
  typed-in table, as Desktop's Enter data writes it ([formats/data-sources.md](../formats/data-sources.md),
  *Desktop's "Enter data"*). `columns` are names or `{name, type}` (`text`, `whole`, `number`,
  `fixed`, `date`, `datetime`, `logical`; no type: detected); `rows` are lists of texts, numbers,
  booleans or `null`, texts read in `culture` (default: the model's query culture).
  `replace: true` rewrites an existing table (Edit data). The answer gives the types and culture
  used.
- **`table.entered_data {name}`** (read): reads a typed-in table back as
  `{name, columns: [{name, type}], rows, culture, shape}`, `shape` being `enter_data` or
  `table_literal`; a table loaded from another query is refused.

### Power Query editor

What Home › Transform data does in the app, as commands. The step
commands take the query's M (`expression`, the editor's draft) or a query of the model
(`name`, a shared query or a table's M partition) and return the new M: they change nothing in
the model, as the editor's steps stay in the editor until Close & Apply.

- **`query.list {}`** (read): the model's queries, `{queries: [{name, source: table|query,
  expression, partition, partitions, description, hidden, group, parameter, function_parameters}], data_root}`, in
  the editor's order: the model's `PBI_QueryOrder` annotation (`query.move`), then the queries
  it does not list, in model order.
- **`query.steps {name? | expression?, partition?}`** (read): the applied steps, the variables
  of the query's top-level `let` with their M as written (`steps: [{name, expression,
  function, description}]`; a step's `description` is the `//` lines right above its name, its
  Properties), the `in` expression (`result`) and the step it names (`result_step`). A query
  that is not a `let` is one step `Source`; the first step added wraps it as
  `let Source = … in Source`.
- **`query.preview {…, step}`**: the query as it is at that step (the steps up to it, then
  `in <step>`). Nested values (a merge's table column) show as `[Table]`, `[Record]`, `[List]`.
  `queries: [{name, expression}]` passes the editor's drafts of the other queries, read in place
  of the model's (a merge or a reference sees them as the editor has them; `query.profile` takes
  them too). A date/time or duration column says its M type (`date_kind`: `date`, `datetime`,
  `duration`…), and its values are written as the query has them: a `time` without a date
  (`08:30:00`), a `datetimezone` with its offset (`2024-01-31T08:30:00+02:00`), in a column of no type
  too; `query.export` and `query.step_diff` write them so, `query.check` accepts them with or without. A
  loaded table keeps no offset, as in Desktop. The filter menu's value list writes `#date` or `#datetime` literals, and a
  duration (loaded as a number of days) is compared with `#duration` literals.
- **`query.expand_columns {name? | expression?, partition?, step?, column, limit?, queries?}`**
  (read): the columns Expand can offer for a column of nested values, read from the data as the
  editor's Expand menu lists them: the nested tables' column names and the records' field names in
  the order first seen, over the column's first `limit` values (default 1000, at most 100000),
  `kind` (`table`, `record`, `mixed`, `none`), `kinds` (every kind seen), `rows_read` and
  `complete` (false: more values than were read, the list may be incomplete; the app's Load
  more reads 100000). `query.apply_step {step: {kind: expand, column, columns, prefix?, record?}}`
  then expands it, `Table.ExpandTableColumn` or, with `record: true`, `Table.ExpandRecordColumn`.
- **`query.detect_types {name? | expression?, partition?, step?, columns?, queries?}`** (read):
  Detect data type: the types of the columns named (default all) read from the first 200 rows with
  the model's culture, as `change_type`, the step to add with `query.apply_step` (null when no
  column has one); `left_out` names the columns of tables, records, lists or binaries.
- **`query.apply_step {name? | expression?, after?, step: {kind, …}, step_name?, ui_language?}`**:
  one step after `after` (default the last step), written as Power Query writes it, named as
  the editor names it (`Filtered Rows`, a second `Changed Type` being `Changed Type1`; with
  `ui_language` `fr`, BIcraft's own French names, `Lignes filtrées`, `Type modifié1`, which the
  app's French editor passes). Kinds:
  `filter_rows`, `remove_columns`, `keep_columns`, `rename_columns`, `change_type`,
  `promote_headers`, `sort`, `remove_duplicates`, `replace_values`, `group_by`, `merge`,
  `expand`, `append`, `add_column`, `split_column`, `unpivot`, `pivot`, `custom` (Insert step
  after). The model keeps the query as it was: for a query named by `name`, `applied` is false and
  `next` says what stores the new text (`partition.set` or `expression.set`, which a batch gives it with
  `{"$ref": "0.expression"}`). `add_column {name, formula, type?}` takes Custom column's data type as a Change type
  name, written after the formula; `filter_values {column, values, exclude?}` (a column
  filter menu's value list:
  `each ([C] = a or [C] = b)`, or `each ([C] <> a and …)` with `exclude`). `filter_rows` takes
  a second condition on the same column, `and: {op, value}`, written `each [C] >= a and [C] < b`
  (a histogram range); such a step has no settings to read back and is edited as M. On a
  duration column, the numbers `filter_rows` and `filter_values` take are days and are written
  as `#duration(...)` literals (`{"duration": days}` is accepted too), so the step evaluates.
  Rows:
  `remove_top_rows`, `remove_bottom_rows`, `keep_top_rows`, `keep_bottom_rows` `{count}`,
  `keep_range {first?, count}`, `remove_alternate_rows {first?, remove?, keep?}`,
  `remove_blank_rows`, `remove_errors` / `keep_errors {columns?}`, `replace_errors {columns,
  value}`, `fill_down` / `fill_up {columns}`, `reverse_rows`, `transpose`, `demote_headers`.
  Columns: `reorder_columns {columns}`, `duplicate_column {column, name?}`, `add_index {name?,
  start?, step?}`, `merge_columns {columns, delimiter?, name?, add?}`, `conditional_column
  {name?, rules: [{column, op, value, output}], otherwise?}` (`each if … then … else if … else
  …`), and `column_op {op, columns, add?, name?, text?, end?, count?, start?, number?}`: the
  Transform and Add column menus' Format (`lower`, `upper`, `proper`, `trim`, `clean`,
  `prefix`, `suffix`), Extract (`length`, `first_chars`, `last_chars`, `text_range`,
  `before_delimiter`, `after_delimiter`, `between_delimiters {text, end}`), Date (`age`,
  `year`, `month`, `day`, `quarter`, `month_name`, `day_name`, `day_of_week`, `week_of_year`,
  `week_of_month`, `day_of_year`, `days_in_month`, `start_of_*` / `end_of_*` of `month`,
  `year`, `quarter`, `week`, `day`, `date_only`), Time (`time_only`, `hour`, `minute`,
  `second`, `start_of_hour`, `end_of_hour`), Duration (`duration_days`, `duration_hours`,
  `duration_minutes`, `duration_seconds`, `total_years` (total days / 365), `total_days`,
  `total_hours`, `total_minutes`, `total_seconds`), Standard (`add`, `subtract`, `multiply`,
  `divide`, `integer_divide`, `modulo`, `percentage`, `percent_of`, each with `number`),
  Scientific (`abs`, `power {number}`, `square_root`, `exponent`, `log10`, `ln`, `factorial`),
  Trigonometry (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`), Rounding (`round`, `round_up`,
  `round_down`) and Information (`is_even`, `is_odd`, `sign`) items, in place
  (`Table.TransformColumns`) or as a new column (`add: true`, `Table.AddColumn` from the first
  column), with the `Text.*`, `Number.*`, `Date.*`, `Time.*` and `Duration.*` functions of the
  M reference (`age`: `Date.From(DateTime.LocalNow()) - _`, which needs the refresh clock).
  Start and End of day or hour are typed `datetime` whatever the column's type. The Standard
  menu over several columns of Add column is `calculate {op, columns, name?}`, a new column of
  `add` (`List.Sum`) or `multiply` (`List.Product`) over two columns or more, a null counting as
  nothing, or of `subtract`, `divide`, `integer_divide`, `modulo` or `percent_of` over two, the
  first named at the left. `column_arithmetic {op, columns, name?, skip_blanks?}` is the same with a
  blank wherever a value is null (unless `skip_blanks`), `percentage` too. `invoke_function {function,
  arguments: [{column} | {value}], name?}` adds
  the results of a function query over each row, one argument per parameter
  (`query.list` and `query.steps` give a function's `function_parameters: [{name, type}]`).
  `split_length {column, length, parts?}` splits a text every `length` characters into
  `column.1`, `column.2`… `split_positions {column, positions: [0, 6, 14]}` cuts it at these places, a
  column for each, and `split_transition {column, transition: lower_to_upper | upper_to_lower |
  digit_to_non_digit | non_digit_to_digit, parts?}` where its characters change kind. `count_rows` (`Table.RowCount`) and `to_list {column}` (Convert to list
  and Drill down: `Step[Column]`) make the query a value: preview it with `scalar: true`, a list
  showing as a column `List` of its first values. Parse › JSON is `column_op
  {op: parse_json}` (`Json.Document`, typed `any`); Parse › XML `{op: parse_xml}` (`Xml.Tables`,
  typed `table`). `statistics {op, columns, add?, name?}`: the
  Statistics menus, `op` one of `sum`, `min`, `max`, `median`, `average`, `standard_deviation`,
  `count` (`List.NonNullCount`), `count_distinct` (`List.NonNullCount(List.Distinct(…))`); in place
  it reads one column and the query's value becomes that statistic (`List.Sum(Step[Column])`, not a
  table: preview it with `scalar: true`), with `add: true` a new column `name` (default the
  statistic's name) of each row's statistic over `columns` (`each List.Max({[A], [B]})`). A value
  is text, a number,
  true/false, null, `{"date": "YYYY-MM-DD"}` or `{"datetime": "YYYY-MM-DDTHH:MM:SS"}`. The
  step that read `after` next (or the result) reads the new step.
- **`query.edit_step {…, step, formula?, settings?, new_name?, description?}`**: the formula bar
  (a leading `=` is dropped), the step settings gear (`settings`: the `{kind, …}` of
  `query.apply_step`, written anew over the step it read), a rename (the references to a renamed
  step follow) or the step's Properties: `description` (text, or null to remove it) is written
  as `//` lines right above the step's name, one per line, indented as the name (BIcraft's
  reading of where Power Query keeps a step's description: a line comment before the step; not
  compared with a file Desktop saved). A step moved takes its description with it.
  `query.steps` gives each step's `settings` when its M reads back as one of the transforms that
  ask values (filter rows, a filter's value list, choose columns, replace values, group by,
  merge, append, pivot, split, keep and remove rows, replace errors, index, merge columns,
  split by number of characters, expand, invoke custom function, conditional column, custom column with or
  without its type, the column operations with a
  value, and those without one added as a new column: Year, Is even…), else null; such a step
  is edited as M. With `settings`, `input` names the step those settings read.
- **`query.remove_step {…, step, until_end?}`**: what read the step reads the step before it; the
  first step goes only when no step reads it. `until_end: true` (Delete until end) removes the
  step and every step after it in one call: the step before becomes the result; refused on the
  first step and while a step kept reads one removed.
- **`query.move_step {…, step, to}`** (Move up, Move down): `to` is `up`, `down` or the place (0
  the first), reached one place at a time. Where the step passed is the one the moved step reads,
  the chain follows: the moved step reads what that step read, that step reads the moved one, and
  what read the moved step next reads that step; steps that do not read each other just swap. A
  move is refused, naming the steps, when a step would go before the step it reads (the step it
  passes reads no step before it, or is the first). `query.steps` gives each step's `move_up` and
  `move_down`, whether a move takes it there. Nothing in the model changes; returns
  `query.steps`'s answer with `step`, the step moved.
- **`query.apply {queries: [{name, expression}], data_root?, allow_connectors?, refresh?, groups?, moves?, loads?}`**
  (Close & Apply): writes
  the changed queries back in one undo step, all or nothing. A table loaded by one M partition is
  reloaded by BIcraft's M evaluator (its columns follow the query's; its partition keeps its name,
  mode and properties), and so is each table whose query reads a changed shared query; a new name
  becomes an import table, as `source.load` makes. `refresh: false` writes the text only, as
  `partition.set` and `expression.set` do. `renamed: [{name, new_name}]` renames model queries
  or tables first (the M of the other queries follows); `removed: [name]` deletes them last,
  refused while another M query still reads one. The editor's queries list waits for it too:
  `groups: [{op: add|rename|remove|order, folder, new_folder?, position?}]` (after the renames, in order),
  `moves: [{name, group}]`, `loads: [{name, load}]` (Enable load; a new query with `load:
  false` is written as a shared query) and `includes: [{name, include}]` (Include in report
  refresh, after the loads), as `query_group.*`, `query.set_group`, `query.set_load` and
  `query.set_refresh` do; closing the editor without applying drops them. `descriptions:
  [{name, description}]` (a query's Properties; null removes it) writes the table's or shared
  query's description, as `table.set` and `expression.set` do, and `order: [name]` (the
  queries list's order after Move up and Move down) is written last to `PBI_QueryOrder`, as
  `query.move` writes it, the queries it does not name after, as they were. A query's
  `function_of` (a new function made by Create function) ties it to its sample: the function
  gets Desktop's `mAttributes` binding, and from then on each Close & Apply that changes the
  sample writes the function anew from it (its parameters as the sample now reads them), a
  rename of the sample follows into the binding, and an edit of the function's own text unties
  it; `functions` in the answer lists the functions written anew.
  A table of several partitions, all M, gets the text in its first M partition and every
  partition is run (the first last, so its columns' order and types win): they must give the
  same columns, and `rows` is their sum. An incremental refresh range partition (`policyRange`)
  runs the table's query with `RangeStart` and `RangeEnd` bound to its `start` and `end` (a
  `let` around the query), and the policy's `sourceExpression` follows the query; a table with
  another partition that is not M is refused while `refresh` is on, the error naming each such
  partition and why BIcraft cannot run it from the query (a DAX partition's rows come from its
  DAX expression, an entity partition's from another semantic model or a lakehouse; `refresh:
  false` writes the text only). Each calculated table whose DAX reads a reloaded table
  (directly, through a measure or through another such table) is listed with `source:
  calculated`, `recalculated: true`: when the file's data is written (saving a PBIX with data),
  every calculated table and calculated column that reads a table given new rows is recalculated
  over them, as a refresh recalculates it (one BIcraft cannot evaluate keeps its stored values,
  and the save names it in `warnings`); what reads none is left as it is.
- **`query.list {}`** also gives each query's `group` (a table's: its first M partition's
  `queryGroup`) and `load` (true for a table, false for a shared query), and `groups: [{folder,
  description}]`, the model's query groups (those it lists, then any a query names).
- **`query_group.add {folder, description?}`**, **`query_group.rename {folder, new_folder}`**,
  **`query_group.remove {folder}`**, **`query.set_group {name, group}`**: the model's query
  groups (TMSL `queryGroups[]`, TMDL `queryGroup`, a PBIX's `QueryGroup` rows), one undo step
  each, applied at once (the app's editor holds its changes until Close & Apply, `query.apply`). A nested group's folder is its path,
  `Parent\Child`; names compare without case. A rename moves its queries and subgroups; a
  removal moves them to the parent group (out of every group at the top level), no query is
  deleted. `query.set_group` sets a shared expression's `queryGroup`, or the `queryGroup` of each
  M partition of a table,
  listing a new group and its parents.
- **`query_group.order {folder, position}`**: the group moves to `position` (0-based, past the
  end: the last) among the groups of its parent; each sibling keeps its place in a
  `PBI_QueryGroupOrder` annotation on its `queryGroups[]` entry: the place among the siblings,
  as Desktop 2.161.851.0 saved it (2026-12-18, nested groups included). A new group
  (`query_group.add`, `query.set_group` to a new group) gets its place after its siblings at
  once, as Desktop numbers every group when it saves. `query.list` gives the groups in that order, each
  followed by its subgroups (those without the annotation after, in model order). One undo
  step; the app's editor holds it until Close & Apply (`groups: [{op: order, folder,
  position}]`).
- **`query.move {name, to: up | down | place}`** (Move up, Move down of the queries list): the
  query moves among the queries of its group (the queries in no group among themselves; `place`
  0-based, past the end the last); the model's `PBI_QueryOrder` annotation (a JSON list of the
  query names, which Desktop writes; added when the model has none) keeps the order, the
  group's queries taking their new order in the places they held there, as Desktop 2.161.851.0
  saved it after a Move up (2026-12-18). Refused at the ends.
  One undo step; the app's editor holds it until Close & Apply (`order`).
- **`query.set_load {name, load, data_root?}`** (Enable load): `load: false` turns a table of one
  M partition into a shared M query of the same name, text and group (the table goes; refused
  while it has measures, calculated columns, hierarchies or relationships, or DAX or the report
  reads it); `load: true` loads a shared M query (not a parameter) into a new import table, its
  rows run by BIcraft's M evaluator, refused with nothing changed when it gives no table. One undo step, applied at once.
- **`query.set_refresh {name, include}`** (Include in report refresh): `include: false` writes the
  table's `excludeFromModelRefresh: true` (TMSL, TMDL, the PBIX metadata; `true` removes it), so
  `model.refresh` and `model.refresh_schema` without `tables` skip the table, listed in
  `skipped`, and naming it in `tables` still refreshes it. Refused for a query that is not loaded.
  `query.list` gives each table's `include_in_refresh` (null for a query that is not loaded). One
  undo step ([formats/data-sources.md](../formats/data-sources.md), *Refresh scope*).
- **`query.new {kind?: blank|duplicate|reference|column, of?, expression?, names?, step?, column?}`** (read): a new
  query for the editor's drafts, named as the editor names it (`Query1`; `Sales (2)` for a
  duplicate or a reference of `Sales`), its M `let Source = "" in Source` (blank; with
  `expression`, that text, checked as M: the editor's Paste), the draft (duplicate) or `let
  Source = Sales in Source` (reference); `column` (Add as new query) takes the steps up to `step`,
  then the list of `column`'s values, and names the query after the column. Nothing changes until `query.apply` loads it.
- **`query.extract_previous {…, step, new_name?, names?}`** (read; Extract previous): the steps
  before `step` become a new query (`new_name`, default `Query1`, `Query2`…), its result the
  step just before; the query then starts with a step `Source = <new query>` (the extracted
  step's name when a step kept is named `Source`), `step` and the steps after it kept as written.
  Refused on the first step and when a step kept reads an extracted step other than the one just
  before. Returns `query.steps`'s answer with `extracted: {name, expression}`. The editor adds
  the new query not loaded; nothing changes until `query.apply`.
- **`query.convert_parameter {…, to: parameter | query}`** (read; Convert to parameter,
  Convert to query): a query whose value is one literal (text, number, `true` or `false`,
  `#date(…)`, `#datetime(…)`, `#datetimezone(…)`, `#time(…)` or `#duration(…)` of numbers),
  alone or as a `let` of one step it returns, becomes `value meta [IsParameterQuery=true,
  Type="…", IsParameterQueryRequired=true]` with the literal's type; `to: query` keeps a
  parameter's value alone. Returns `query.steps`'s answer with `parameter`. The editor greys
  Convert to parameter on a query that loads (a parameter is not loaded).
- **`query.create_function {…, new_name?, names?, queries?}`** (read; Create function): a new
  function query `let Source = (City as text, …) => <the query's M> in Source`, the form Desktop
  writes: each parameter the query reads (the editor's drafts in `queries` first, then the
  model's), in the order it first reads it, becomes the function's parameter of the same name,
  typed from its `Type` (`any` without one); a query that reads none gives `() => …`. Refused on
  a parameter or a function. With `of` (the sample query's name, with `expression`) the answer
  also gives `m_attributes` (`[ FunctionQueryBinding = "{""exemplarFormulaName"":""Sales""}" ]`,
  the mAttributes Desktop writes on the function), `group` (a new group named after the
  function) and `grouped` (the sample, its parameters
  and the function, which Desktop moves into that group). Returns `{name, expression, of,
  parameters, m_attributes?, group?, grouped?}`; the editor adds it not loaded, in that group,
  and Close & Apply ties it (`query.apply` `function_of`): the function then follows its sample
  ([formats/model-objects.md](../formats/model-objects.md), *Create function*).
- **`query.combine_files {…, of?, after?, column?, file?, item?, skip_errors?, detect_types?}`** (read; Combine
  files): the files of a folder's list (its `Content` column) read as the example `file` is and put one after
  the other. Returns `query.steps`'s answer for the query with its new steps, and `queries` (`Parameter1`, `Sample
  File`, `Transform File`, `Transform Sample File`, each with its `group`, `load: false` and the function's
  `function_of`), `files`, `items`, `item`, `example` (its first 20 rows) and `warnings`. Give them to
  `query.apply` (`queries`, `loads`, `moves`): change `Transform Sample File`, the function follows it. The columns are
  the example's; a file that cannot be read fails the query unless `skip_errors`
  ([formats/data-sources.md](../formats/data-sources.md#the-steps-of-combine-files-and-of-the-splits)).
- **`query.functions {queries?}`** (read; Invoke custom function): the queries that are functions
  (the editor's drafts first), each with its `parameters` (`name`, `type`, `nullable`,
  `optional`), read from the M text without evaluating it. `query.apply_step {step: {kind:
  invoke_function, function, arguments: [{column} | {value}], name?}}` adds a column calling one
  for each row: `Table.AddColumn(Prev, "Name", each Fn([City], 5))`.
- **`query.column_from_examples {…, step?, examples: [{row, value}], columns?, new_name?, limit?}`**
  (read, as `query.preview` with `allow_connectors`; Column from examples): the M formula that
  gives the values typed for some of the rows read (`row` 0-based; `limit` rows, default 100).
  BIcraft's own search over a small set of expressions: a text as it is, in another case, trimmed,
  its length; part of a text (before, after or between delimiters, its first, last or middle
  characters, its digits); texts, numbers and date parts joined with fixed text; part of a date or
  time and the usual date formats; a number rounded, formatted, padded with zeros, or the range it
  falls in (`20-29`); a number changed by one constant (two examples or more); two numbers added,
  subtracted, multiplied or divided. At most 500 formulas are tried, each evaluated by BIcraft's M
  evaluator over the query's own rows; the simplest that gives every example is returned:
  `{found: true, formula, type, new_name, values (the column over the rows read), errors, fits,
  others: [{formula, differs}], ambiguous, apply}`. `ambiguous` says that another formula about as
  simple fits the examples and gives other values elsewhere (`differs` rows): one more example settles it. `apply`
  is the `add_column` step to give `query.apply_step`; nothing is added before. When none fits:
  `{found: false, reason}`. Not compared with what Desktop finds.
- **`query.rename {name, new_name, queries: [{name, expression}]}`** (read): a query renamed in
  the drafts; returns the drafts whose references follow. Nothing changes until
  `query.apply {renamed}`.
- **`query.folding {name? | expression?, partition?, data_root?, allow_connectors?,
  timeout_ms?}`** (read; writing for the roles with `allow_connectors`, as `query.preview`): the
  folding indicator of each applied step, for the query that ends at that step: `folded` (it goes
  to the source as one request), `partial` (the source runs part of it, BIcraft the rest over the
  rows it returns), `not_folded` (no source that folds) or `unknown` (not evaluated, with
  `reason`), with `connector` and `native_available`. No remote table's rows are read; navigation
  listings and column lists may be. A query that calls no connector and is given none is
  `not_folded` at every step without being evaluated (its errors are the preview's to show). `connectors` (also in every `query.steps` answer) names the
  `allow_connectors` families the query calls, itself or through the model's queries.
- **`query.native {…, step?}`** (View native query): `{native, kind: sql|url, folding,
  connector}` for a folded step, the text BIcraft would send (nothing is sent; a Databricks
  statement lists its parameters as `-- :p0 = value (TYPE)` comments), else `native: null` with
  `reason`. See [formats/data-sources.md](../formats/data-sources.md), *Folding indicators*.
- **`query.diagnose {…, step? | all_steps?}`** (Diagnose step): the query at that step (default
  the result; `all_steps`: each step in turn) evaluated as a refresh does, with BIcraft's own
  `elapsed_ms` (the steps before it included), `rows`, `columns`, `error`, and `requests`:
  each request sent to a source (`list` of a navigation node, `query` of a table) with its native
  text, rows and BIcraft's own time. Never Desktop's figures.
- **`query.start_diagnostics {}`**, **`query.stop_diagnostics {}`**, **`query.diagnostics {}`**
  (editors only on a server; no revision, no undo step): between the two, each evaluation of a
  query in the session (`query.preview`, `query.profile`, `query.step_diff`,
  `query.expand_columns`, `query.export`, `query.column_from_examples`) is recorded: `query` (a
  draft's name comes from `query.preview {of}`), `step`, `rows` or `error`, the steps read from
  kept tables and those evaluated, BIcraft's own `elapsed_ms` and the `requests` sent to its
  sources. Recording changes nothing in how a query is evaluated. The last 2000 evaluations are
  kept until the next start. Not recorded: `query.diagnose`, `model.refresh`, and the small reads
  that locate an M error's first step. Never Desktop's figures, nor its diagnostics tables.
- **`query.profile {name? | expression?, partition?, step?, column?, full?}`** (read, as
  `query.preview` with `allow_connectors`): the editor's data profiling, as Microsoft Learn's
  "Using the data profiling tools" describes View › Column quality, Column distribution and
  Column profile. Over the first 1000 rows ("Column profiling based on top 1000 rows"), or the
  whole result with `full: true` ("based on the entire data set"). Each column has `count`,
  `valid`, `errors`, `empty` (null or empty text) and their shares, `distinct`, `unique` (values
  seen once), `distribution` (its 30 most frequent values with their counts) and, when the load
  kept it, its M type (`date_kind`, as `query.preview` gives it); `column` names
  a column whose `statistics` (count, errors, empty, distinct, unique, min, max; for numbers
  average, sample standard deviation, zero, even, odd; for text empty_string) and 100 most
  frequent `values` come back too. Error values are counted per column by BIcraft's evaluator
  (they load as blanks elsewhere); which statistics Desktop shows for each type was not compared.
  With `full: true`, a CSV or Parquet query the fast paths read, or a connector's folded query
  (PostgreSQL, MySQL, Db2, SAP HANA, Databricks, Snowflake, SQL Server), is streamed: its rows are counted
  chunk by chunk as the source sends them and never held, whatever their number (what is kept
  is each column's distinct values and their counts); another query is evaluated whole under the
  evaluator's caps ([data-sources.md](../formats/data-sources.md), *Fast CSV loading* and
  *Connectors*).
  The `column` of a number, date or datetime column also has a `histogram` (BIcraft's
  own): `{kind: number | date | datetime, step, bins: [{from, to, count}], binned, nulls,
  errors}`, over the same rows. Each bin holds the values from `from` up to `to` (excluded); null
  and error values are counted apart. The bins come from the smallest and largest value only, so
  the same values always give the same bins: numbers step by 1, 2 or 5 times a power of ten
  (about ten bins, never below 1 for a whole-number column), each bin starting on a multiple of
  the step; dates and datetimes take the first calendar step that gives at most 12 bins (5, 15
  or 30 minutes and 1 to 12 hours for datetimes, then a day, a week from Monday, 1, 3 or 6
  months, 1, 2, 5, 10… years), each bin starting on its unit's first instant (`step` names it).
  At most 20 bins; the work is bounded by the column's distinct values, which the profile keeps
  anyway. Times and datetimezones have none (`null`); a duration, loaded as a number of days,
  gets a number histogram in days, and a range or filter on it writes `#duration` literals so
  the step evaluates. A range filters the step with one
  `query.apply_step {step: {kind: filter_rows, column, op: greater_or_equal, value: from, and: {op:
  less, value: to}}}` (dates as `{date}` or `{datetime}`); the editor's column profile draws the
  histogram and a click on a bar adds that step.
- **`query.step_diff {name? | expression?, partition?, step?, queries?, limit?}`** (read, as
  `query.preview` with `allow_connectors`; BIcraft's own, the editor's View › Step
  changes): the step (default the result; not the first) and the step before it, both read as
  `query.preview` reads them, at most `limit` rows each (default 1000, at most 10000), and what
  changed between them. `columns`: `added` and `removed` (`{column, type, position}`),
  `renamed` (`{before, after, position}`: a column only before and one only after at the same
  position, of the same type, with the same values) and `retyped` (`{column, before, after}`, the
  `data_type` or date kind as `query.preview` gives it). `rows`: matched by their whole value over
  the columns both steps have (renamed ones included, retyped ones left out since their values
  change with the type), `removed` and `added` each give a `count` and their `first` five rows
  (`{row, values}` in that step's column order); `order_kept` says whether the matched rows kept
  their order; when both steps have as many rows and the rows that differ are at the same places,
  they are the same rows changed in place: `changed: {rows, cells, columns: [{column, count}],
  first: [{row, column, before, after}]}` (the first 20 cells) lists them and `removed` and
  `added` are empty. `before` and `after` give each step's columns, rows read and `truncated`;
  `bounded` is true, and `note` says so, when a step has more rows than were read: the
  comparison then covers the first rows only.
- **`query.check {name? | expression?, partition?, step?, queries?, columns?, ordered?,
  min_rows?, max_rows?, rows?, no_errors?, limit?, explain?}`** (read, as `query.preview` with
  `allow_connectors`; BIcraft's own, in the command palette as "Check query output"): runs the
  query, or the query up to `step`, as `query.preview` does and compares what it gives with an
  expected shape, so an agent can test the M it wrote and a test suite can keep a query from
  drifting. `columns` lists names or `{name, type}` (a `data_type` as `query.preview` gives it,
  a date kind, or `text`, `whole`, `number`, `currency`, `logical`), in that order unless
  `ordered: false`; `min_rows` and `max_rows` bound the row count; `rows: [{index, values:
  {column: value}}]` names cells whose values are compared with `query.preview`'s (numbers within
  a relative 1e-9, dates as `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM:SS`); `no_errors` (default true)
  makes any error cell a difference. At most `limit` rows are read (default 10000, or the row
  bounds; at most 100000), plus one to tell there are more: the bounds and row indexes must fit
  in it, and a count past it shows as `{more_than: limit}`. Returns `{ok, differences: [{kind,
  location, expected, actual}], columns, rows_read, truncated, …}`, with kinds
  `column_missing`, `column_unexpected`, `column_type`, `column_order`, `row_count`,
  `row_missing`, `value` and `errors` (a column's error count, with `context`: where its first
  error value starts, *M error context* above, for the first ten such columns, else null). A
  query that does not evaluate is an error of the call, not a difference, unless `explain: true`
  and the error is an M error: then `ok: false` and one difference of kind `error` (`location:
  {step, row?, column?}`, `actual`: the error, `context`).
- **`query.export {name? | expression?, partition?, step?, queries?, out}`** (writes `out`, as
  `query.preview` otherwise): every row of the query (or of the query at `step`) to a CSV file,
  as the editor's Home › Output data exports a query's results (seen in Desktop 2.159.1231.0;
  BIcraft's button is Home › Export results). Evaluated as `query.preview` is, without its row
  limit (the evaluator's row cap applies); the file is written as `visual.export_data` writes
  CSV: UTF-8 with a byte order mark, a header row, CRLF line ends, text that starts with `=`,
  `+`, `-` or `@` prefixed with `'`. Returns `{name, step, source, path, bytes, columns, rows,
  elapsed_ms}`. Only CSV: the file formats Desktop offers there were not compared.
- **`query.dependencies {queries?: [{name, expression, load?}]}`** (read): the graph of View ›
  Query dependencies (Microsoft Learn, "Query dependencies"), over the model's queries (each
  table's partition and each shared expression) or the editor's drafts. `nodes` have an `id`,
  a `kind` (`source`: a data source call and its literal arguments; `query`; `parameter`;
  `table`: a query loaded into the model; `model_table`), a `name` and a `layer` (sources at 0,
  each query after the queries it reads, model tables last); `edges` go from what is read to what
  reads it (`source`, `reference`, `load`); `unparsed` lists queries whose M does not parse
  (drawn without edges). A reference cycle keeps both edges and does not loop (the layering
  stops after a bounded number of passes). The diagram's layout is
  BIcraft's own, not compared with Desktop's.

Only the steps edited change: every other byte of the query (comments, line breaks,
indentation) is kept, so a query Desktop wrote reads back step by step. The function shapes
follow the public Power Query M function reference; the English step names follow queries saved
by Desktop (a Desktop in another language names its steps in that language; BIcraft writes the
English names, or its own French ones with `ui_language: "fr"`).

### Editing queries without running them (M9.7)

For projects whose sources are not to be reached (a database, no credential here, …), M can be
checked and edited without being evaluated (`run_command` for each):

- **`m.validate {expression, shared_expressions?, names?}`** (a library function given a number of
  arguments it does not take is a warning, `m-argument-count`; `model.validate` also finds queries that read
  one another in a circle, `m-cyclic-reference`, an error): syntax errors with line and column
  (`m-syntax`), names that are not a step of the query, a query or parameter of the open model
  (unless `shared_expressions: false`), a name in `names`, nor a library function
  (`m-undefined-name`, error), and dotted names BIcraft does not know (`m-unknown-function`,
  warning only). Also returns the steps, the result type when the text tells it and the library
  functions used (`evaluated` by BIcraft, `documented`, `connector`). `model.validate` reports
  the same for every M partition and shared expression under `m` (its `valid` includes them),
  and under `relationships` (`{valid, checked_count, invalid: [{name, from, to, message}]}`, also
  in `valid`) the relationships Power BI Desktop does not open: a one-to-one relationship with
  single-direction cross filtering (Desktop 2.158 refuses the PBIX or PBIP; repair it with
  `relationship.set {cross_filter: "both"}`).
- **`m.format {expression | name, partition?, apply?, max_width?, indent?, tabs?}`**:
  lays the M out (one `let` step per line, the result after `in`, groups kept on one line when
  they fit in `max_width`, default 100, else one item per line; `indent` spaces, default 4, at
  most 16, or tabs). Only white space changes: tokens, comments, texts and quoted identifiers stay
  as written, and the result is checked to parse to the same tree (else the text is refused).
  Idempotent. Returns `{name, source: query|table|expression, expression, changed, applied}`.
  Without `apply` nothing changes (no undo step, no new revision; readers may run it); with
  `apply: true` the named query or table partition takes the formatted text through
  `expression.set` or `partition.set`, one undo step, nothing when it is already formatted.
  Details in [formats/data-sources.md](../formats/data-sources.md) *Formatting*.
- **`m.complete {expression, cursor? | line?, column?, table?, columns?, queries?, steps?,
  explicit?}`**: what may come at the cursor (characters from the start, or `line`
  and `column` from 1; default the end of the text). Returns `{replace: {start, end}, items:
  [{label, insert, kind, detail}]}`: `kind` is `function`, `constant`, `keyword`, `step` (the
  text's own `let` steps and `steps`), `query` (the open model's queries and `queries`, quoted
  as `#"…"` when they must be) or `column` (inside `[ ]`: `columns` and the columns of the model
  table `table`, inserted with their `]`); `detail` is a function's signature or a constant's or
  keyword's description. Names that start with what is typed come first, then those with a
  dotted part that does (`SelectR` finds `Table.SelectRows`), then those that contain it; at
  most 200. Without `explicit` the list opens only on a name being typed or inside `[ ]`; never
  in a comment or a text. The functions are BIcraft's catalogue of those its evaluator runs
  (`bicraft-mlang`, our own one-line descriptions), not every function of the M library.
- **`m.signature {expression, cursor? | line?, column?}`**: the innermost call of a library
  function around the cursor (a call of a step or another function is looked through):
  `{function: {name, signature, description, params: [{name, optional}]} | null, argument,
  active}`, where `argument` counts the commas typed at that call's level (those in lists,
  records and texts do not count) and `active` is the parameter it fills (null past the last).
- **`m.hover {expression, cursor? | line?, column?, table?, columns?, queries?, steps?}`**:
  the name on or just before the cursor, `{hover: {name, kind, range, signature, params,
  description} | null}` with the kinds of `m.complete`. The three commands change nothing,
  evaluate nothing and are open to readers.
- **`partition.set {table, partition?, expression, kind?, mode?}`** (alias
  `table.set_partition`): replaces a partition's source in place. The table, its columns,
  lineage tags, relationships, measures and the partition name stay; the result has
  `previous_expression`. M must pass `m.validate` (errors refuse unless `force`), DAX binds as a
  calculated table. Changing an M table into a calculated one (or back) is refused while it has
  data columns. A calculated table's new expression gives its columns again (`columns: {added, removed, retyped}`);
  `columns.report` lists what the report still binds to those removed, as `column.remove` does, with a warning.
  `partition.add` / `partition.remove` manage tables with several partitions.
- **Shared expressions**: `expression.add` (gets a lineage tag and Desktop's `PBI_ResultType`),
  `expression.set`, `expression.rename` (the M queries that use the name follow, quoted where
  needed: `m_rewritten`) and `expression.remove` (refused while M uses it, unless `force`).
  Query names are unique across tables and shared expressions.
- **`PBI_QueryOrder`**, Desktop's list of queries (model annotation), follows every command
  like Desktop: a new M table or shared expression is appended, a removed one dropped, a renamed
  one renamed in place (a case-only rename too). A table that becomes a query later (its
  partition switched to M by `partition.set`) is appended at the end, after the expressions, and
  dropped when it stops being one; extra M partitions of a query table change nothing. A model without the annotation gets it with its first query; a model
  that has queries but no annotation, or an annotation that is not a JSON list, is left alone.
- **On a PBIX with data** the stored rows came from the old query, and Desktop never stores a
  model whose query and data differ. `file.save` therefore reloads a table whose partitions
  changed (BIcraft's Power Query and DAX evaluators), and `partition.set` refuses a source that
  reaches a connector, directly or through another query, with the advice to save the file as a
  PBIP, edit it there and refresh in Desktop. For the same reason `expression.set` is refused
  when a loaded table uses the expression; `expression.rename` rewrites the queries that use it,
  which the save runs again, so it is refused when BIcraft cannot run one. PBIP, PBIT and model.bim are edited fully.

### Data sources and environments

The sources of the M queries can be listed and moved without running them: `sources.list`,
`sources.rebase` (path roots, optionally relative to a `RootFolder`-style text parameter;
servers, databases, Databricks hosts, URLs) and the profiles of `bicraft.env.yaml` (`env.apply`,
`env.check`). Only literals are rewritten, the rest of the M stays byte for byte, and each rewrite is
one edit with a `dry_run` preview. See [sources-env.md](../dev/sources-env.md).

Edit parameters (Home › Transform data's menu) sets the current values of the model's Power Query
parameters without a profile: `parameter.list {}` reads them (`{parameters: [{name, type, value,
m, editable, allowed?, description, used_as}]}`, each `value` as `parameter.set` takes it back:
text, number, true/false, `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM:SS`, `HH:MM:SS`), and
`parameter.set {values: {name: value}, dry_run?}` writes them, typed against each parameter's
Type and list of allowed values as `env.apply` types a profile's; one wrong name or value
refuses them all. One edit; the tables load the new values at their next refresh.

## Undo, redo and atomic batches

- **Every command that changes the model or the report is one undo step**: `edit.undo {steps?}`
  and `edit.redo {steps?}` move through them, `edit.history` lists them (label, command ids,
  time). Read-only commands, failed commands and commands that change nothing add no step. Undo
  and redo bump `revision`, so the live viewer follows.
- **What undo restores**: the in-memory model and report, their read errors, the model diagram and the
  editor settings, the confirmation to ignore privacy levels, and the `dirty` / `report_dirty` flags.
  The flags are recomputed against the last open or save: undoing past a
  save makes the session dirty again; redoing back to the saved state makes it clean.
- **Several editors of one session** (`bicraft-cli serve`): a step says who made it, by the identity the
  server knows (a hash of it). `edit.undo` and `edit.redo` move the caller's own steps. Where someone else
  edited since, the step's change alone is merged out of the model and the report as they are now
  (`crates/engine/src/history_merge.rs`); when the other changed the same value, or uses what the step
  added, the call fails, changes nothing and names what stands in the way. `anyone: true` moves the last
  step whoever made it. `file.open`, `model.new` and `template.new` are refused while someone else has
  unsaved edits in the open file. Callers the server does not tell apart (no authentication, stdio, the
  desktop app) are one person: all as before.
- **A text written from an older one.** `measure.set`, `column.set`, `partition.set` and each query of
  `query.apply` take `expected_expression`, the formula the new one was written from: refused, changing
  nothing, when the object has another by now. The formula bar and the Power Query editor send it.
- **What undo does not touch**: files. `save`, `save_as` and `new_project` are not undone, nor are they
  steps, and the open file stays the one they wrote; saving again after the undo writes the file as it
  was. `open_file` and `new_model` clear the history. The commands undo leaves say so in
  `list_commands` (`not_undone`).
- **The rows of a PBIX.** Until the next save, a PBIX shows the rows its edited model stands for: a
  renamed table or column keeps its rows, and new data and changed calculated tables and columns are
  evaluated. A save that drops rows (a table removed, given new data, a column's type changed) leaves the file's
  former data in memory for the steps before it, so undoing them brings the rows back even when no source
  can be read again; undo after a `model.refresh` keeps the new rows.
- **Bounds**: the last 100 steps or about 256 MB of snapshots, whichever comes first; the data
  kept from former saves goes first, then the oldest steps. Snapshots are shared between steps (a report
  edit does not copy the model), so a step usually costs one copy of the part it changed.
- **`batch` is atomic by default.** If a command fails, the session goes back to its state before
  the batch: model, report, flags, history, and the open file when a step opened another file or
  started a new model. The result says which command failed (`failed_index`, `failed_command`,
  `rolled_back: true`) and carries the results of the steps before it. Files written by save
  steps inside the batch stay written; the session is then marked dirty. A committed batch is a
  single undo step. `edit.undo` / `edit.redo` cannot run inside an atomic batch. Pass
  `"atomic": false` to keep the steps before a failure applied (each its own undo step).
  `bicraft-cli run` behaves the same (also with `--file commands.json`); `--no-atomic` turns it off.

### Macros

`macro.record` / `macro.stop {name}` note the commands a session runs, from a button or from an agent, as a macro to play on
another report: `macro.check {name, visuals, values}` says what it would change, `macro.run` plays it as one undo step, all or
nothing. The commands a macro may hold, its targets and its questions: [macros.md](../macros.md).

### Steps that use earlier results

A step of `batch` (or of a `bicraft-cli run --file` commands file) can use a value an earlier step
of the same batch answered, so a dependent edit needs no round trip. Any parameter value, at any
depth, that is an object whose only key is `$ref` is a reference:

```json
{"commands": [
  {"command": "visual.add", "name": "chart",
   "params": {"page": "Overview", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200}},
  {"command": "visual.bind",
   "params": {"page": "Overview", "visual": {"$ref": "chart.visual"}, "role": "Values", "field": "Sales[Region]"}}
]}
```

- **`STEP.PATH`.** `STEP` is the earlier step's index, from 0 as `failed_index` counts, or the
  `name` that step was given; `PATH` is a dotted path into its result: object keys, or an array
  index (`0.pages.1.name`). `{"$ref": "0"}` is the whole result. A step `name` is unique in the
  batch, not empty, not a number and without a dot.
- **Why an object and not a string.** A string such as `"${0.visual}"` could be meant literally:
  DAX, M, text box content and titles may hold any text. No command takes an object whose only
  key is `$ref`, so a reference never changes what an existing call means.
- **Checked before anything runs.** A reference to a step that does not exist, to the step
  itself or to a later one, or to a name no step has, refuses the batch: the error names the
  step (`failed_index`, `failed_command`) and the reference, `rolled_back` is `false` and no
  command ran. A path the earlier result does not have is only known when the step is reached:
  that step fails, naming the reference and the missing part, and an atomic batch rolls back as
  one.
- The value is copied as it is (a string, a number, an object). The server's rules for paths
  and roles apply to the value the step runs with.

## Auto-recovery (`recovery.*`)

A host that turns auto-recovery on (the desktop app, `bicraft-cli serve --recovery-dir`) journals
every edit since the last save in a per-user folder, never next to the file
([recovery.md](../dev/recovery.md)). `recovery.list {all?}` shows this session's journal and the edits
other sessions left for the open file (`offers`: id, edits, date, `base` same, changed or
missing, `recoverable`, `why`, the data sources `data_root` and `cache_abf` and those gone in
`data_missing`) and the journals running sessions hold (`held`: the instance's process id and
start); `recovery.apply {id?}` replays one through the normal commands (stopping at the first
failure, `{applied, total, failed, kept}`; `kept`: the journal stays, for the edits after it) and puts back its data sources (`data`); `recovery.discard {id?, all?,
current?}` drops them. Each command's `replay` (exact, copy, skip, base) says how it is journaled;
commands with outside inputs write a full recovery copy instead of a line. `bicraft-cli mcp` and the
CLI keep no journal.

## Report rules

- **The report comes with the file.** `open_file` reads it next to the model: PBIR
  (`definition/`) or the legacy `report.json` of a PBIP, PBIR parts or `Report/Layout` of a
  PBIX/PBIT. A report that cannot be read is reported in `report_error`; the model stays usable.
  After `new_model`, `new_report {pages?}` starts a blank report.
- **Pages** are found by name or display name (case-insensitive; a display name shared by two
  pages is ambiguous). New pages and visuals get 20-hex-digit names, like Desktop's. Display names
  are unique.
- **Fields** are written `Table[Column]`, `[Measure]` (or `Table[Measure]`), or an aggregated
  column `Function(Table[Column])` with `Sum`, `Avg`, `Count` (distinct count), `Min`, `Max`,
  `CountNonNull`, `Median`, `StandardDeviation` or `Variance`. Table names use DAX quoting
  (`'Order Lines'[Qty]`). They are resolved against the model, which fixes their spelling; an
  unknown table, column or measure is rejected unless `force: true`. Without a model,
  `Table[Name]` is bound as a column, unchecked.
- **Roles** are the visual's data roles: `Values` (card, table), `Category`, `Y`, `Series` (the
  legend), `Tooltips`, `Rows` (small multiples) for charts, `Rows` / `Columns` / `Values` (matrix),
  `Values` (slicer)… `visual.options {visual_type}` lists each built-in type's roles with their
  kind and limits (`data_roles`, `role_conditions`, `required_roles`; see
  `docs/formats/visual-roles-bb.md`). `visual.add`, `visual.bind` and `report.apply` check them: an
  unknown role (with a "did you mean", Legend → Series…), a measure in a column-only role
  (Category, Series, Rows…) and too many fields (a card's second value, a second legend field, two
  Y measures with a legend) are errors unless `force: true`; a role spelled with another case is
  rewritten to Desktop's; a visual missing what it needs to draw (no Category or Y on a chart) gets
  a warning. `visual.bind` only judges what the new field adds. A custom visual the report embeds is
  checked the same way against the roles and conditions its package declares
  (`report.custom_visuals` lists them; [formats/pbiviz.md](../formats/pbiviz.md) "Data roles"), and
  `report.validate` only warns of them; one without a package, Q&A, scorecards and AI narratives
  are not checked.
- **Report-level measures** (`reportExtensions.json`, or a legacy layout's `modelExtensions`):
  `report_measure.list`, `report_measure.add {table, name, expression, format_string?, data_type?,
  description?, display_folder?, hidden?, force?}`, `report_measure.set {name, table?, expression?,
  …}` (`null` clears a property) and `report_measure.remove {name, table?}`. Their DAX is validated
  against the model with the other report measures in scope (invalid DAX is refused unless
  `force`); `dataType` defaults to the expression's type. Fields `[Name]` / `Table[Name]` resolve
  to them like model measures. On a legacy layout that has report measures, `add` writes the shape
  Desktop writes there (`dataType` as its numeric code, `formatInformation`), `set` changes
  `expression`, `hidden`, `data_type` and `format_string`; `description` and `display_folder` are
  refused (their legacy form was not observed), and a legacy layout without report measures refuses
  `add` (convert to PBIR first). Not opened in Desktop after such an edit (2026-11-24).
- **`validate_report`** returns errors for schema problems, duplicate page or visual names, a
  missing active page, and every field of a visual, filter or formatting rule that the model does
  not have (bookmarks give warnings). Filters are checked against their `type`: a relative date
  filter on a column that is not a date, a text operator on a column that is not text and a
  literal of the wrong type for its column are errors (Desktop shows an error in the visual); a
  `type` that does not match the shape of its conditions, or a measure filtered by a categorical
  filter or on a page, is a warning. Hierarchies, hierarchy levels and date variations used by
  visuals and filters must exist in the model (errors), and so must the column of a date
  variation's date table a field names (`Column` over a `PropertyVariationSource`). Bookmarks are checked for their active
  page, the pages, visuals and groups they hold state for, captured visual types, target visuals
  and their filters; all bookmark findings are warnings, because Desktop opens and applies them
  anyway (`docs/formats/pbir.md`, "Report validation against Desktop"). Data roles are checked per visual type (above), including the field kinds some combinations need (a scatter chart or map with details takes summarized X/Y, not raw columns) and, with the model, that the fields of a multi-field slicer or list slicer are hierarchically related (one table, or tables linked by one chain of active relationships); both are errors, as Desktop shows an error in the visual (`docs/formats/visual-roles-bb.md`). A scorecard holding a field is an error. Report-level
  measures are validated: their DAX, their table, name clashes with the model, and references to
  report measures that do not exist are errors; in a legacy layout, a `dataType` that is no known
  numeric code, or a `modelExtensions` shape that a PBIR save would leave out, is a warning. Warnings
  (counted in `warning_count`) flag texts
  under 8 pt, data labels that do not contrast with the bar they are in (less than 4.5:1), visuals that
  stick out
  of their page (saying by how many pixels on which edge) and pairs of visible visuals that overlap
  (`{page, visual, other}`). Overlaps of 1 px or less, hidden visuals, a visual and its own group,
  and a shape or image that wholly holds the other visual (a background) are not reported.
  `valid` is `error_count == 0`; `next` names the command that repairs what was found, where one does.
- **Model edits keep the report honest.** `table.rename`, `table.remove`, `column.set` (rename),
  `column.remove`, `measure.set` (rename), `measure.remove` and `measure.move` return `report`:
  `affected_bindings` (page, visual, role, field), `other_references` (filters and formatting, by
  location) and their counts. Renames and moves rewrite them when given `update_report: true`;
  removals never touch the report (rebind with `bind_field` / `visual.unbind`). A rewrite also
  renames the `queryRef` Desktop derives from a field's name (`Sales.Total` → `Sales.Revenue`,
  `Sum(Sales.Amount)` → `Sum(Sales.Price)`) and every place a visual names it: the selectors of
  series colors and labels, conditional formats and analytics lines, `SelectRef` values,
  expansion states, the phone layout (`mobile.json`) and the visual's state in bookmarks, so the
  formatting follows the field (`report.query_refs_updated` counts them). A `queryRef` that is
  not Desktop's name for its field, or whose new name another field of the visual already has,
  is kept, and so are the references to it; `nativeQueryRef` (the name visual calculations use)
  is never changed.
- **Saving.** `save` writes the model and, if it was edited, the report of a PBIP project as PBIR.
  A legacy `report.json` project is converted: `definition/` is written, `definition.pbir` is
  raised to version 4.0 (3.0 without `.platform`), and `report.json` is removed only after that
  succeeded. `save_as` / `new_project` write the open report into the new project. A
  `model.bim` holds no report (`save` warns).
- **Saving a PBIX/PBIT.** `save` (and `save_as` to a `.pbix`/`.pbit` of the same kind) writes
  only what has unsaved edits, and every other part keeps its bytes:
  - the **model** when it was edited (PBIX: metadata edits, and structural edits with their
    data: tables, columns and relationships added, removed or renamed, `table.import` /
    `table.set_data`, calculated tables and columns evaluated; see `pbix-package.md` §8. PBIT:
    the TMSL text). An unedited model keeps its compressed `DataModel` as is, so a report-only
    save does not re-compress it;
  - the **report** when it was edited, **in the form the file holds**: PBIR parts under
    `Report/definition/` (changed documents rewritten, new pages and visuals added, removed ones
    deleted; untouched documents keep their bytes) or the legacy `Report/Layout` (patched in
    place: untouched pages and visuals keep their text). A legacy report is never converted to
    PBIR. An edit the legacy layout cannot carry (theme, bookmarks, page bindings, report
    settings) fails the save with the list, and nothing is written.
  - `SecurityBindings` is removed whenever a report part changes: Desktop refuses a file whose
    report parts no longer match it, opens the file without it, and writes a new one on its next
    save (`security_bindings_removed`, plus a warning).
  The result has `model_saved`, `report_saved`, `report_format` (`pbir` / `legacy`),
  `report_parts` (`changed`, `added`, `removed` counts) and `security_bindings_removed`. The file
  is replaced atomically; `save` keeps the previous one as `<name>.bak` unless `backup: false`.
- **Conversions** (`save_as` to another kind of file, or `convert {from, to}`; CLI: `bicraft-cli
  convert IN OUT [--format F] [--report-format keep|pbir] [--no-cache] [--empty-tables]
  [--data-root DIR] [--overwrite] [--strict]`).
  Everything goes through the model and report; the target format comes from `format` or the
  extension (`.pbix`, `.pbit`, `.bim`, anything else a PBIP project):

  | From \ to | PBIP (TMDL / TMSL) | PBIT | PBIX |
  |---|---|---|---|
  | PBIX | model + report + `.pbi/cache.abf` (the `DataModel`, with metadata edits written in) | model schema + report | (same kind: `save`) |
  | PBIT | model + report, no cache | (same kind) | built from scratch (below) |
  | PBIP | the other model format; the newest rows as `.pbi/cache.abf` | model schema + report | with `.pbi/cache.abf`, it becomes the `DataModel`, with the newer rows of the last `model.refresh`; otherwise built from scratch, from those rows where there are some |
  | `model.bim`, new model | model + blank report | model schema + blank report | built from scratch |

  - **Built from scratch** (`built_from_scratch: true`; `docs/formats/datamodel-fresh.md`): an
    empty database image gets every table as a structural save adds it: M queries run in
    BIcraft's Power Query evaluator (files only under `data_root`), calculated tables and
    columns in its DAX evaluator. A table whose source BIcraft cannot run (database, web and
    script connectors, functions its evaluator lacks such as `Identity.From`) is refused with its name;
    `empty_tables: true` writes it without rows, keeping its query, for Desktop to load on
    refresh (listed in `empty_tables`), whatever steps its query takes before that source.

  - The report keeps its form: a legacy report stays legacy (`report.json` in a PBIP,
    `Report/Layout` in a package, with its unsaved edits patched in) unless `report_format:
    "pbir"`, which converts it (also between two files of the same kind) and counts the
    legacy-only properties it drops in `warnings`. A PBIR report cannot become legacy.
  - `cache` (PBIP targets): default on when the source has data; `false` skips it
    and the rows of the last `model.refresh`; `true` fails
    when there is no data. Without a cache Desktop opens the project without data until refresh.
  - The model diagram and the report's `StaticResources/` and `CustomVisuals/` files are carried
    over. `SecurityBindings` and parts with no counterpart in the target (e.g. `DataMashup`,
    `Connections`) are named in `warnings`.
  - A PBIX from a project is refused when its model differs from the cache in ways the data cannot
    follow (Desktop must refresh and save first). Long paths: same `strict` / `long_paths` rules as
    `new_project`. Existing `.pbix`/`.pbit`/`.bim` targets need `overwrite`; projects are never
    replaced.
  - The result: `saved`, `format`, `converted_from`, `report_format`, `report_converted_to_pbir`,
    `model` (tables, measures, relationships), `report` (pages, visuals), `cache` (PBIP) or `data`
    (PBIX), `warnings`. The written file is read back before the session switches to it.

## Layout

`page.arrange` and `visual.place` compute positions so an agent never does pixel arithmetic.
Results are whole pixels and deterministic; a layout that cannot fit is an error that names the
visual and says how much room is missing, and nothing changes.

**Page layout** (`layout` of `page.arrange`):

| Value | Meaning |
|---|---|
| absent, `null`, `"shelf"` | shelf packing, 16 px margin and gutter |
| `{"shelf": {"margin"?, "gutter"?}}` | shelf packing with these spacings (px, rounded) |
| `"grid"` | a 12-column, 8-row grid, 16 px margin and gutter |
| `{"grid": {"columns"?, "rows"?, "margin"?, "gutter"?}}` | 1 to 100 columns and rows |

The *content area* is the page minus the margin on each side. Grid cells split it evenly, with the
gutter between them.

**Visual placement** (`place` of a `visuals` entry; `null` or absent means automatic):

| Shape | Layout | Meaning |
|---|---|---|
| `null`, `{}` | both | default size for the visual type (below) |
| `{"width"?, "height"?}` | shelf | pixels, or `"NN%"` of the content area *gutters included*: `"50%"` + `"50%"` fill one shelf |
| `{"col", "row", "col_span"?, "row_span"?}` | grid | 0-based cell, spans default to 1 |
| `{"col_span"?, "row_span"?}` | grid | flows into the first free area, row by row, after the explicit cells |
| `{"x", "y", "width", "height"}` | both | a fixed rectangle on the page, kept as given |

Default sizes (shelf share of the content area / grid span on a 12 x 8 grid, scaled to other
grids): cards, KPIs and slicers 25% x 20% / 3 x 2; text boxes 100% x 10% / 12 x 1; buttons and
navigators 1/6 x 10% / 2 x 1; images and shapes 1/6 x 20% / 2 x 2; every other visual 50% x 40% /
6 x 3. On a 1280 x 720 page, a row of four cards and four charts fill the page.

Shelf packing goes left to right and starts a new shelf under the tallest visual of the previous
one. In a grid, cells outside the grid and overlapping cells are errors.

- Without `visuals`, `page.arrange` lays out every visible top-level visual in reading order
  (top to bottom, then left to right). With `visuals`, only those, in that order; the others keep
  their position. A visual inside a group cannot be listed: arrange its group, and the members
  move and scale with it.
- `dry_run: true` returns the positions without changing anything.
- Both commands keep `z` and the tab order, and return the overlaps left on the page in `warnings`.

```json
{"page": "Overview", "layout": {"grid": {"columns": 12, "rows": 8}},
 "visuals": ["card1", "card2",
             {"visual": "chart1", "place": {"col": 0, "row": 2, "col_span": 12, "row_span": 6}}]}
```

## Visual properties

A visual's title, sort, visual-level filters and formatting form one `props` object.
`visual.props` reads it; `visual.set_title`, `visual.set_sort`, `visual.filter`,
`visual.clear_filters` and `visual.format` each change one part (and `report.apply` takes the
whole object per visual). Each returns `{page, visual, changed, changes, props}`: `changes` lists
what was written, and is empty (and the report stays clean) when the visual already had those
values. Values are compared by meaning, so applying the same props twice, or the `props` a visual
returns, changes nothing. Every value is checked before anything is written. Properties you do not
name are left as they are.

| Key | Shape | Written to |
|---|---|---|
| `title` | `"text"` (text, shown), `{text?, show?, font_size?, color?, alignment?: left\|center\|right, bold?, italic?, underline?, font_family?}`, `null` (back to the default) | `visualContainerObjects.title` |
| `sort` | `{field, direction?: asc\|desc}`, a list of at most 10 (the next ones order the ties), or `null`. The field must be bound to the visual or exist in the model. Default direction: `desc` for measures and aggregations, `asc` for columns | `query.sortDefinition` |
| `filters` | the complete list of visual-level filters (see below); `[]` removes them | `filterConfig.filters` |
| `format` | the groups below, plus `objects` | `visualContainerObjects`, `objects` |
| `series`, `colors` | per-series / per-category formatting (below) | `objects` entries with a selector |
| `conditional` | conditional formats (below) | `objects` entries with a selector |

**Filters.** Fields are written as elsewhere (`Product[Color]`, `[Total]`, `Sum(Sales[Amount])`).

| Filter | Shape | PBIR `type` |
|---|---|---|
| basic | `{field, in: [values]}` or `{field, not_in: [values]}`, columns only, up to 1,000 values | `Categorical` |
| advanced | `{field, op, value}`, or `{field, conditions: [{op, value}, {op, value}], logic?: and\|or}`. `op`: `=`, `<>`, `>`, `>=`, `<`, `<=`, `contains`, `not_contains`, `starts_with`, `not_starts_with`. `= null` means "is blank" and `<> null` "is not blank". Works on columns, measures and aggregations | `Advanced` |
| top N | `{field, top: N, by: "[Measure]" or "Sum(T[C])", direction?: top\|bottom}`, field is a column | `TopN` |
| relative | `{field, relative: {range: last\|next\|this, count?, unit, include_today?}}`, field is a date column. `unit`: `days`, `weeks`, `months`, `years`, `calendar_weeks`, `calendar_months`, `calendar_years`, `minutes`, `hours` | `RelativeDate`, `RelativeTime` |
| verbatim | `{raw: {...}}`: a PBIR filter object kept as given and matched by its `name` (Include, Exclude, tuples…). `visual.props` returns filters it cannot express this way | as given |

Any filter also takes `hidden` and `locked` (hidden or locked in view mode). With a model, values
are typed by the column: text `'Red'`, int64 `5L`, double `100D`, decimal `2.5M`, dates
`datetime'2024-01-31T00:00:00'` (written `"2024-01-31"` or `"2024-01-31T08:00:00"`); values for
measures are doubles. A filter on a field that already has one is updated in place and keeps its
name. A filter left out of the list is removed. A filter left out that sits on an automatic filter
card (a bound field, `howCreated: Auto`) loses only its condition, and the card stays. New filters
get a 20-hex-digit name and `howCreated: User`, as in Desktop.

**Format groups.** Setting a group to `null` removes its formatting. Setting one property to `null`
removes that property. Colors are `#RGB`, `#RRGGBB` or `#RRGGBBAA`, and transparency is 0–100.

| Group | Shape | PBIR object |
|---|---|---|
| `background` | `bool` \| `{show?, color?, transparency?}` | container `background` |
| `border` | `bool` \| `{show?, color?, radius?, width?}` | container `border` |
| `padding` | number (all sides) \| `{top?, bottom?, left?, right?}` | container `padding` |
| `shadow` | `bool` \| `{show?, color?, transparency?}` | container `dropShadow` |
| `header` | `bool` \| `{show?}` (the visual header icons) | container `visualHeader` |
| `alt_text` | string | container `general.altText` |
| `subtitle` | like `title` | container `subTitle` |
| `data_labels` | `bool` \| `{show?, font_size?, color?}` | `labels` |
| `legend` | `bool` \| `{show?, position?: Top\|Bottom\|Left\|Right\|TopCenter\|BottomCenter\|LeftCenter\|RightCenter\|TopRight\|BottomRight, font_size?}` | `legend` |
| `x_axis`, `y_axis` | `bool` \| `{show?, title?: bool, font_size?, color?}` | `categoryAxis`, `valueAxis` |
| `objects` | `[{object, property, value, selector?, state?, target?: visual\|container}]` | any |

`objects` is the escape hatch. A value can be:

- a boolean, written `true`
- a number, written `12D`
- a string, written `'text'`
- `{color: "#hex"}`
- `{literal: "3L"}`: a literal kept exactly as written
- a PBIR value (`{expr: …}` or `{solid: …}`), kept verbatim
- `null`, which removes the property

The target defaults to the container when the object and property exist in
`visualContainerObjects`; misspelt container properties are refused. A `selector` addresses the
entry with that exact selector. Without one, the entry without a selector is used, except for
stateful objects (below).

**State selectors.** The new card (`cardVisual`), the new slicers (`listSlicer`,
`advancedSlicerVisual`), buttons (`actionButton`), navigators (`pageNavigator`,
`bookmarkNavigator`) and shapes (`shape`) draw most of their formatting from a *state* entry,
`"selector": {"id": "default"}` (or `hover`, `press`, `selected`, `disabled`…). Power BI Desktop
ignores those properties in the entry without selector: an `accentBar` color written there is
silently not drawn. So an `objects` item for a stateful object goes to the `default` state entry;
`state: "hover"` (any state the object takes) targets another one, and `state: "none"` the entry
without selector. Setting `show` in the `default` state also writes it to the entry without
selector, where Desktop reads the on/off toggle of button and shape fills and texts (Desktop's own
files carry both). `state` is refused on objects without states (a card's `overFlow`, an
`advancedSlicerVisual`'s `layout`, a shape's `shape`, every `textSlicer` and `basicShape` object: Desktop reads
those without selector), on container objects, and together with `selector`. `visual.props` and
`report.extract` list the stateful objects' formatting as `format.objects` items (`state` given
when it is not `default`), so re-applying them changes nothing. `report.validate` warns about
formatting Desktop ignores because of its selector (it does not rewrite it): properties of
stateful objects other than `show` found only in the entry without selector (files written
before), a button fill / text or shape text without `show` in the entry without selector, a card
entry whose selector combines `id` with `metadata`, and properties of objects Desktop reads
without selector (a card's `overFlow`, a shape's `shape` and `rotation`, …) found only in a
`default` state entry. The list of stateful objects per visual type is
in `docs/formats/visual-options.md`, "State selectors".

### A heat grid

For days across, hours down and the colour by the value, call `visual.heat_grid` once: do not add a
matrix, then its conditional format, its totals and its widths.

```json
{"page": "Overview", "rows": "Visits[Hour]", "columns": "Visits[Day]", "measure": "[Visits]", "width": 900, "height": 520}
```

What it writes is a `pivotTable` like any other: `visual.format`, `visual.conditional` and Power BI
Desktop's own dialogs edit it. Read the answer: `scale_reason` says why it took one colour direction or two,
`notes` why figures were hidden or columns scroll, and **`model_changes` what it changed in the model** (a text
column of days, months or hours given its calendar order, by a column that says it or two hidden ones it adds):
tell the person, or pass `order: "keep"` to leave the model alone. Sizes follow the visual when the
command runs: after a resize, call it again on the visual. Called again it also sets again the options it is not given.

### Series and conditional formatting

`series`, `colors` and `conditional` format one series (a measure of a chart, a column of a
table) or one category value. `visual.series` and `visual.conditional` set them, and
`visual.format` and `report.apply` take them too. They are patches: what they do not name stays.
`visual.props` returns them, and re-applying that changes nothing.

A **target** says what is formatted:

- `"[Total]"`, `"Sales[Amount]"`, `"Sum(Sales[Amount])"`: a field bound to the visual. It is
  written as Desktop does, `"selector": {"metadata": "Sales.Total"}` (the projection's
  `queryRef`).
- `"Product[Name]=Bikes"`: one value of a column, for one bar or one legend item. It is written
  `{"data": [{"scopeId": {"Comparison": {"ComparisonKind": 0, "Left": <column>, "Right":
  <literal>}}}]}`, and the value is typed by the column (`'Bikes'`, `3L`, `2.5D`, dates).
  `{field, value}` is the same with a JSON value: a number, `null` for blank, or text.

```json
{"colors": {"[Total]": "#118DFF", "Product[Name]=Bikes": "#E66C37"},
 "series": [{"target": "[Margin]", "line": {"width": 3, "style": "dashed"},
             "labels": {"show": true, "color": "#444444"}}]}
```

| `series` item key | Shape | PBIR object |
|---|---|---|
| `target` | as above (required) | the entry's `selector` |
| `color` | `"#hex"` \| `null` | `dataPoint.fill` |
| `labels` | `bool` \| `{show?, color?, font_size?, position?, display_units?, precision?}` \| `null` | `labels` |
| `line` | `{show?, width?, style?: solid\|dashed\|dotted, show_marker?, marker_shape?, marker_size?}` \| `null` | `lineStyles` |
| `objects` | `[{object, property, value}]`, values as in `format.objects` | any |
| `clear` | `true` removes every entry with this target first | |

`colors` is a short way to write `color`. Values are checked against the catalog. The object must
take selectors (`visual.options` shows `selectors`). Entries with other selectors (`id`, roles)
are left alone.

Power BI Desktop 2.158 behaves like this:

- A bar chart with one series takes its bar color from the default color, the `dataPoint` entry
  without a selector, and ignores a per-measure (`metadata`) color. So on a column, bar
  (clustered, stacked, 100%), funnel, ribbon or combo chart whose only field in `Y` is the target,
  with nothing in the legend (`Series`) or the combo's line values (`Y2`), a target's `color` /
  `colors` entry is written as that default entry. A per-measure color already there is kept
  (`visual.props` lists it under the series' `objects`); `null` removes both. Line and area charts
  do the opposite (they use the per-measure color and ignore the default one), so there the
  per-measure selector is written as usual. `visual.props` gives the default color back as the
  series' `color`, so re-applying it changes nothing.
- Per-value colors (`Product[Name]=Bikes`) apply to a chart with one series; with several measures
  Desktop colors by measure and ignores them. Per-measure colors on charts with several measures
  work.
- Per-series `labels` change the labels' color and size once data labels are on
  (`format.data_labels: true`). A series' `labels.show: true` alone does not turn them on.

A **`conditional`** item is `{target?, series?, occurrence?, apply_to?, rule}`:

- `target`: on tables and matrices `background`, `font_color`, `icon`, `data_bars` or `web_url`
  (`values.backColor`, `values.fontColor`, `values.icon`, `columnFormatting.dataBars`,
  `values.webURL`). On cards it is `font_color` (`labels.color`) or `category_color`
  (`categoryLabels.color`), and on charts `data_color` (`dataPoint.fill`) or `label_color`
  (`labels.color`, the data labels). Every visual also takes the container's targets, one value
  for the whole visual written in `visualContainerObjects` (the object's entry without selector):
  `title_text`, `subtitle_text` (a field value: the title from a text measure), `title_color`,
  `title_background`, `subtitle_color`, `visual_background` and `border_color`; they take no
  `series` and no `apply_to`. Any other target is written `{object, property}`, and the catalog
  must mark that property `conditional`. When `target` is left out, it follows the rule (icons,
  data bars, web URL), or else defaults to `background`, `font_color` or `data_color`.
- `series`: the bound column or measure that gets the format. It is written as the selector's
  `metadata`. Tables need it, but it defaults to the rule's field when that field is bound. `occurrence`
  says which
  binding when the field is bound more than once (default 1).
- `apply_to`: `values` (the default), `values_and_totals` or `totals`. It is written
  `{"data": [{"dataViewWildcard": {"matchingOption": 1|0|2}}], "metadata": …}`. Data bars use
  `{"metadata": …}` alone.
- `rule: null` removes the conditional format.

| Rule | Shape | Written as |
|---|---|---|
| `gradient` | `{field, min, mid?, max, empty?}`. A stop is `"#hex"` (lowest, middle or highest value), `{color, value}` (a number) or `{color, value, percent: true}` (a percent, 0 to 100, of the range from the lowest to the highest value). `empty` sets blank values: `zero`, `none` or `"#hex"` | `FillRule` `linearGradient2` / `linearGradient3`, `nullColoringStrategy` |
| `rules` | `{field, cases: [{op, value, color}], else?}`. `op` is one of `=`, `>`, `>=`, `<`, `<=`, or `between` (with `values: [low, high]`, both included). `{gte?, gt?, lte?, lt?, eq?, color}` joins two bounds. `= null` means blank | `Conditional` `Cases` (`Comparison`, `And`), `DefaultValue` |
| `field_value` | `{field, as?: color\|value}`. A column is read through `Min`, which is Desktop's "First" | the field expression (`{solid: {color: {expr}}}` or `{expr}`) |
| `icons` | `{field, cases: [{op, value, icon}] \| preset + thresholds: [low, high], else?, position?: before\|after\|only, align?: top\|middle\|bottom}`. The presets are `circles`, `traffic`, `triangles`, `symbols`, `flags`, `stars` and `arrows`. Icon names are Desktop's (`CircleHigh`, `TrafficLow`, `ColoredArrowUp`…) | `{kind: "Icon", value: {expr: Conditional}, layout, verticalAlignment}` |
| `icon_url` | `{field, position?, align?}`: the measure gives each row's icon as an image URL (Format style Field value) | as `icons`, `value` the measure |
| `data_bars` | `{positive?, negative?, axis?, reverse?, show_bar_only?, min?, max?}`. The colors default to `#118DFF`, `#D64550` and `#000000` | `{positiveColor, negativeColor, axisColor, reverseDirection, hideText, minValue?, maxValue?}` |
| `web_url` | `{field}` | `values.webURL = {expr: field}` |

Gradient, rules and icons need a number: a measure or an aggregation such as `Sum(T[C])`. Rule
values on measures are written as doubles (`1000D`). `visual.props` returns only the conditional
formats it can express this way. Percent-based rules and theme colors stay in the file untouched.
They also stay in place when other formats are re-applied.

```json
{"conditional": [
  {"target": "background", "series": "[Total]",
   "rule": {"gradient": {"field": "[Total]", "min": "#FFF59D", "max": "#1B5E20"}}},
  {"target": "font_color", "series": "[Margin]",
   "rule": {"rules": {"field": "[Margin]", "cases": [{"op": ">=", "value": 300, "color": "#00C853"},
                                                     {"op": "<", "value": 300, "color": "#D50000"}]}}},
  {"series": "[Cost]", "rule": {"icons": {"field": "[Cost]", "preset": "traffic", "thresholds": [300, 700]}}},
  {"series": "[Margin]", "rule": {"data_bars": {"positive": "#42A5F5"}}},
  {"series": "Sales[Region]", "target": "background", "rule": {"field_value": {"field": "Sales[Color]"}}}
]}
```

### Value styles

Colours kept on the model, by value: a column's ordered rules give a value, a list of values or a
range of the column its colours, and every visual that shows the column uses them, written in the
forms Power BI Desktop draws ([formats/value-styles.md](../formats/value-styles.md)). The app's
Value styles dialog (the Data pane's and Model view's column menu, Model › Value styles, the
palette) edits the same rules with a preview of each value's colours.

| Command | What it does |
|---|---|
| `column.set_value_styles {table, column, styles: {rules, fallback?, auto?} \| null, apply?, override?}` | Saves the rules as the column's `BIcraft_ValueStyles` annotation and, unless `apply: false` (default: `auto`), applies them to the report in the same undo step. `null` removes the rules, the colours they wrote and their generated measures. |
| `column.value_styles {table, column, limit?, styles?}` | Read-only: the rules, the generated measures, and the rule and colours each distinct value gets (a spread sample past `limit`); `styles` previews other rules without saving them. |
| `model.apply_value_styles {pages?, visuals?, columns?, override?}` | Writes every styled column's colours into the visuals in scope, one undo step; reports per visual and attribute what it applied and what it skipped, with the reason. |

A rule is `{when, style}`. `when` by the column's type: `{blank: true}`; `{equals: v | [v…],
ignore_case?}`; text `{starts_with | contains: "x", ignore_case?}`; numbers and dates (`YYYY-MM-DD`)
`{gt | gte?: a, lt | lte?: b}`. `style`: `color` (charts), `background` and `font_color` (table and
matrix cells; `color` stands for the background when there is none), each `"#RRGGBB"` or
`{theme: n}` (a chart refers to the theme's colour; every `theme.*` command that changes the theme
rewrites the generated measures' colours, in its undo step); `icon` (table cells), a Lucide name or `{name, color?}` (its colour defaults to
`color` when the style has a `background`, else `font_color`, else the theme's foreground); `image` (tables
and matrices), `https://…`,
`data:image/png;base64,…` or `data:image/svg+xml;utf8,…` (at most 32 KB each, 256 KB per column).
The first rule that holds wins; `fallback` styles the rest, blanks included.

```json
{"table": "Sales", "column": "Region", "styles": {"rules": [
  {"when": {"equals": ["West", "East"]}, "style": {"color": "#118DFF"}},
  {"when": {"blank": true}, "style": {"color": "#C8C6C4"}}
], "fallback": {"color": {"theme": 3}}}}
```

What each visual gets: per-value `dataPoint.fill` entries on a chart's legend values, and on the
categories of a one-series bar or column chart, a pie, donut, funnel or treemap (at most 500
values; past that, a bar or column chart, funnel or treemap takes a "Field value" data colour from
a hidden generated measure, and a pie, donut or legend is skipped with the reason); a "Field value" background or font colour on a table's column cells, or on a matrix's
value cells by its row or column values, read from a hidden measure BIcraft generates and keeps in
step with the rules; an icon before the value in a table's column cells (Icons, Format style Field
value, from a hidden Image URL measure giving each value's Lucide SVG as a `data:` URL, the form
Desktop 2.160 drew; matrices are skipped); an image as a hidden Image URL measure bound to a
table's values right after the column, or last among a matrix's values, unbound when no rule gives
an image. Other visuals and roles are skipped with the reason.
`visual.conditional` takes the same icon form as `{icon_url: {field, position?, align?}}`. A colour or conditional
format the author set is kept unless `override: true`. With `auto` (the default) the rules are
applied again when they change, and to a visual that gets the column (`visual.add`, `visual.bind`,
`visual.move_field`, `visual.set_type`, `visual.bind_hierarchy`; the command's result then has
`value_styles`), in that command's undo step. The generated measures are found by their column's
lineage tag and follow `column.rename`, `column.set` with a new name and `table.rename` (annotation,
name, DAX) in that command's undo step, so none is made twice.

### Visual formatting catalog

`visual.options` lists what can be formatted on each built-in visual type, from Microsoft's
published report theme schema (version 2.157), aligned with Power BI Desktop 2.158's own visual
capabilities (see `docs/formats/visual-options.md`). Text sizes
must be at least 8 (the schema's maximum of 60 is not enforced: Desktop renders larger ones).

- `{}`: the 49 visual types, each with its data roles and object count, and the container objects
  (`title`, `background`, `border`, `dropShadow`…) every type has.
- `{visual_type}`: the type's objects, each with `target` (`visual` for `objects`, `container`
  for `visualContainerObjects`), `selectors` (whether entries may be per series / category /
  measure / state), and its properties: `{name, type, min?, max?, values?, conditional?}` with
  `type` one of `bool`, `number`, `integer` (written `3L`), `text`, `color`, `enum`, `font`,
  `image`, `field`, `other` (anything is kept). `conditional: true` marks properties that take
  conditional formatting (field value, rules, gradients): every literal-typed property, since
  Desktop keeps a field value on all of them.
- `{visual_type, object}`: that object (or both, when a visual and a container object share the
  name, like `general`), with display names and descriptions.

**Every value `visual.format`, `visual.set_title` and `report.apply` write is checked** against
the catalog when the visual type is built in:

- an unknown object or property is refused with a hint: `` `clusteredColumnChart` has no visual
  object `legnd`; did you mean `legend`? ``;
- a bad value is refused with what is expected: `` `transparency` expects a number from 0 to 100;
  got 120D ``, `` `position` expects one of 'Top', 'TopCenter', …; got 'bottom' (did you mean
  'Bottom'?) ``, a whole number for `integer`, a `{color}` for colors, a `'#RRGGBB'` or
  `ThemeDataColor` color;
- field and rule expressions are accepted only on `conditional` properties.

Values a visual already has are not re-checked, so re-applying a visual's own `props` always
works, and `null` (removal) is always allowed. Custom visual types are not checked: the edit is
applied and `warnings` says so.

On BIcraft's own visuals a colour may be written alone, `"value": "#D9820B"`, as well as `{"color": "#D9820B"}` (since 2026-12-30);
another text for a colour is refused.

### Chart specifics

Axes, analytics lines, small multiples and report-page tooltips are visual properties: commands
`visual.axis`, `visual.analytics`, `visual.small_multiples`, `visual.tooltip_page`, and the
`props` keys `axes`, `analytics`, `small_multiples`, `tooltip_page` (`report.apply`,
`report.extract`, `visual.props`). Re-running any of them changes nothing.

- **`axes`**: `{x?, y?, y2?}`. `x` is `categoryAxis`, `y` `valueAxis`, `y2` the secondary axis
  (`valueAxis.sec*` on combo charts, `y2Axis` on line and area charts). Each axis takes `show`,
  `title` (bool, or the title text), `title_text`, `min` / `max` (`start` / `end`) or
  `min_measure` / `max_measure` (a measure evaluated in the visual's filters),
  `start_at_zero: true` (`min: 0`), `scale: linear|log` (`logAxisScale`), `gridlines` (bool or
  `{show, color, width, style}`; not on y2), `display_units`
  (`auto|none|thousands|millions|billions|trillions`), `precision` (0-15), `font_size`, `color`,
  `invert` (not on y2), `type: categorical|continuous` (x only: `axisType`; trend and forecast
  lines need a continuous axis). `null` removes one setting; an axis set to `null` (or `clear: true`) loses
  them all. Desktop has no label-angle or tick-mark setting: `label_angle` / `ticks` are refused.
- **`analytics`**: the complete list of lines (`null` or `[]` removes them all), in the order
  constant, statistical, trend, forecast:
  - `{kind: "constant", value, axis?: "x"|"y"}`: a `y1AxisReferenceLine` (or `xAxisReferenceLine`)
    entry, `selector: {id: "1"}`, `value` a number, or `value_measure` (`"[Goal]"`) in its place;
  - `{kind: "average"|"min"|"max"|"median"|"percentile", measure?, percentile?}`: a
    `referenceLine` entry following one series: `selector: {id, metadata: <queryRef>}` and `value`
    an aggregation of it (`{Aggregation: {Expression: {SelectRef: {ExpressionName}}, Function}}`, or
    `{Percentile: {..., K, Exclusive: false}}`). `measure` defaults to the first measure in `Y`;
  - `{kind: "trend"}`: the `trend` object (one, no selector);
  - `{kind: "forecast", measure?, length?, ignore_last?, confidence?, seasonality?, unit?}`: the
    `forecast` object of line charts (`selector: {metadata, id}`), with its `transform`
    (`algorithm: "Forecast"`, defaults length 10, confidence 0.95); trend and forecast need a
    continuous x axis (`axes.x.type`);
  - `{kind: "error_bars", measure?, upper?, lower?, relative?, bar?, color?, match_series?,
    width?, marker?, marker_shape?, marker_size?, band?, band_style?, band_color?, transparency?,
    data_label?, label_format?, label_color?, tooltip?, tooltip_format?}`: the `error` object, one entry
    per series (`selector: {metadata}`, no id);
    `upper` / `lower` (one at least) are measures or aggregations, `relative: true` adds them to
    the series value; the `band*` keys only where the type has `error.shadeShow` (line charts).
    With a legend every series of the legend gets its bars at its own points; on stacked and 100 %
    columns and bars they sit at the top of the series' segment; on combo charts both the columns
    and the line have them.
    The `errorRange` value is BIcraft's own shape, unchecked ([formats/pbir.md](../formats/pbir.md));
  - `{kind: "anomaly_detection", measure?, sensitivity? (0-100, default 70), marker?,
    marker_shape? (circle|square|diamond|triangle|droplet), marker_size?, marker_color?,
    marker_transparency?, band?, band_style? (fill|line|none), band_color?, transparency?}`: the
    line chart's `anomalyDetection` (one, `selector: {metadata}`); refused with a legend, several
    values or a secondary value, and beside a forecast or a min, max, average, median or
    percentile line (Microsoft Learn's limits). The sensitivity's `transform` is BIcraft's own
    shape, unchecked; the preview adds `data.anomalies` `{column, sensitivity, estimate:
    "bicraft", expected, low, high, anomaly}` per row, BIcraft's own estimate, not Power BI's;
  - `{kind: "ratio_line"}` and `{kind: "symmetry_shading", upper_color?, lower_color?,
    transparency?}`: the scatter chart's `ratioLine` and `plotAreaShading` (one each, no
    selector);
  - every line also takes `label` (`displayName`), `color`, `style` (`solid|dashed|dotted`),
    `width`, `transparency` (not forecast), `show` (default true), and except
    trend/forecast/ratio line `position` (`front|back`) and `data_label`.

  At most one trend, forecast, ratio line and symmetry shading, and one set of error bars per
  series. Lines match the existing entries of their object by place: a matched entry keeps its
  selector id and its other settings (data label colors, shading…); new ones get the next id. An
  entry `report.extract` cannot express comes back as `{object, raw}` and is re-written as is.
  `visual.analytics` also answers `limits` when the visual as set up does not show a line, with why.
- **`small_multiples`**: `{field?, rows?, columns?, title?}`: `field` (a column) is bound to the
  `Rows` role, `rows` / `columns` (1-6) set `smallMultiplesLayout` (`layoutType: 'custom'`),
  `title` (bool or `{show, font_size, color, alignment, position: top|bottom}`) the `subheader`.
  `null` removes all three.
- **`tooltip_page`**: a page name (`visualTooltip`: `show`, `type: 'Canvas'`, `section` = the
  page name), `"none"` (`show: false`), or `"default"` / `null` (removes them).
  `visual.tooltip_page` also takes a display name and warns when the page is not a tooltip page.

Page and layout commands:

- **`page.set_type`** writes `page.type` (`Tooltip` / `Drillthrough`) and `pageBinding` (`name`,
  `type`, `parameters`, `referenceScope: "CrossReport"` for `cross_report`,
  `acceptsFilterContext: "None"` for `keep_all_filters: false`). `fields` (the complete list of
  drillthrough / tooltip fields, columns or `Sum(T[C])` for "summarized") become page filters with
  `howCreated: "Drillthrough"` and binding parameters `{name, boundFilter, asAggregation?,
  fieldExpr}`. A page becoming a tooltip page gets the 320 x 240 tooltip canvas (unless
  `width` / `height` are given). `back_button: true` adds Desktop's Back button (an
  `actionButton` with `visualLink` type `Back`); `false` removes it. `type: "report"` removes the
  type, the binding and the drillthrough filters.
- **`page.interactions`** merges rules into `page.visualInteractions` (`filter` → `DataFilter`,
  `highlight` → `HighlightFilter`, `none` → `NoFilter`; `default` removes the rule). A visual
  group as `source` or `target` stands for every visual inside it (nested groups too): one rule
  per pair between them, a later rule of the call winning for a pair; a group and one of its own
  visuals have no pair and are refused.
  The app's Edit interactions mode (Format tab) sends it with one rule per icon click.
- **`report.settings`** writes `report.json` `settings`: `default_interaction: "filter"` sets
  `defaultFilterActionIsDataFilter: true` (Desktop's report option "Change default visual
  interaction from cross highlighting to cross filtering"; `"highlight"` removes it), and
  `drill_filters_other_visuals` sets `defaultDrillFilterOtherVisuals`. The viewer follows the
  first (a selection filters the visuals that could highlight, unless their rule says
  `highlight`); the second is stored only: the reader's drill follows the visual's own `drillFilterOtherVisuals`
  (`visual.drill_filter`), a visual without it keeping its drill to itself, as Desktop 2.160.1151.0 does
  ([formats/drill-desktop.md](../formats/drill-desktop.md)). The other settings are in the table of *Tools*.
  Returns `{changed}` and every setting; one undo step.
- **`visual.order`** reorders siblings (the page's top level, or one group's members): the listed
  visuals come first (front), unlisted siblings keep their order behind them. The siblings' own
  `z` and `tabOrder` values are redistributed, so front-to-back and tab order stay consistent.
- **`visual.mobile`** writes `visuals/<visual>/mobile.json` (`visualContainerMobileState`), the
  visual's place on the phone layout; other settings of that document are kept. With `snap:
  true` the place goes onto the phone grid Power BI Desktop 2.159.1231.0 draws: x and width on its 18-pixel
  columns, y and height on its 20-pixel rows, at
  least one cell, kept inside its 324-pixel width, as the app's phone canvas snaps. It is not a
  `props` key (it is a separate document). In a PBIX whose report is a legacy `Report/Layout`
  the phone layout is the visual container's layout with id 1 (plus `singleVisual.mobileObjects` /
  `mobileVcObjects`), and that is what is edited and saved.
- **`visual.mobile_auto {page}`** remakes the page's phone layout in one step by BIcraft's own
  rule (not Desktop's; docs/dev/interface.md "Mobile layout"), **`visual.mobile_remove_all {page}`**
  takes every visual off it. `visual.copy`'s clip carries the copied visuals' phone documents
  (`mobile`), which `visual.paste {mobile: true}` and `visual.duplicate {mobile: true}` use to
  place the new visuals on the phone layout as well.
- **Saving into a PBIX/PBIT** keeps every edit above. A PBIR package gets the PBIR documents
  (`mobile.json`, page `type` / `pageBinding` / `visualInteractions`, the theme file,
  `resourcePackages` and `themeCollection.customTheme`, selector entries). A legacy
  `Report/Layout` package gets the legacy form of selectors, analytics, axes, interactions
  (`config.relationships`), page types and phone layouts; what it has no form for (page bindings
  of tooltip / drillthrough pages, themes and `resourcePackages`, bookmarks, other PBIR documents)
  fails the save with the list, and nothing is written.

## Report themes

A report's look comes from `report.json` `themeCollection`: a **base theme** (one of Desktop's
monthly themes, `baseTheme`, embedded under `StaticResources/SharedResources/BaseThemes/`) and an
optional **custom theme** (`customTheme`) layered on top: what the custom theme does not set comes
from the base theme. The `theme.*` commands edit the custom theme the way Desktop stores an
imported one:

- the file `StaticResources/RegisteredResources/<theme name><16 digits>.json` (the digits come from
  the file's bytes, so the same theme always gets the same file name);
- an item `{name, path, type: "CustomTheme"}` in the `RegisteredResources` package of
  `resourcePackages` (created, before `settings`, when missing);
- `themeCollection.customTheme = {name, reportVersionAtImport, type: "RegisteredResources"}`, where
  `reportVersionAtImport` is `{visual, report, page}` from the report's schema versions (a version
  string for report schema 1.x/2.x).

Rules:

- **A new report** (`report.new`, `project.new`) references the base theme Desktop 2.160.1233.0
  gives a new blank report, `Fluent2-CY26SU11`, by name only: its file is Desktop's and is not
  embedded, and Desktop draws the report with that theme all the same
  ([formats/pbip.md](../formats/pbip.md#base-theme-of-a-new-report-2026-12-13)).
- **Targeted edits** (`set_colors`, `set_text_classes`, `set_visual_style`) change the custom theme,
  creating it when the report has none. A new custom theme is named `Custom theme` and starts from
  the embedded base theme's `dataColors`, `background`, `foreground`, `tableAccent` and sentiment
  colors (only a name when the base theme is not embedded). `null` removes a key, so the base
  theme's value applies again; containers left empty are dropped.
- **Colors** are `#RGB`, `#RRGGBB` or `#RRGGBBAA`. `data_colors` replaces the whole list (1 to 200
  colors).
- **`set_visual_style`** writes `visualStyles.<visual_type>.*.<object>[entry].<property>`. The entry
  is the one whose `$id` is `state` (e.g. `hover`), else the one without `$id` (kept first). Values
  are theme JSON: `true`, `12`, `"Top"`, `{color: "#hex"}` (written `{"solid": {"color": "#hex"}}`)
  or any other theme value. When the visual catalog knows the visual type, the object, the property
  and the value's type and range are checked (errors unless `force`); an unknown visual type (a
  custom visual) is a warning.
- **Validation.** Every theme is checked against Microsoft's report theme JSON schema
  (`reportThemeSchema-2.157.json`, vendored with the visual catalog). Problems fail the command with
  their JSON pointers unless `force: true`, which installs the theme and lists them in `warnings`.
  Editing a theme that already had problems only fails on new ones.
- **Idempotent, all or nothing.** A command that leaves the theme as it was changes nothing (not the
  files, not the unsaved-changes flag). Replacing or removing the custom theme drops its old file
  and resource item unless something else registers them, so no resource dangles and
  `report.validate` stays clean. Results: `{changed, created?, name, resource, removed_resource?,
  theme_name, resolved, warnings}`.
- The live viewer's `theme` (and the visuals' `format`) reflect the edits at once.
- **Desktop behaviour** (2.158): data colors, `visualStyles` (card label size and color, title color,
  borders) and imported themes show as expected. Desktop's built-in visual styles take precedence
  over `textClasses` for visual titles and axis labels, so a text class alone may not change them;
  set the visual style instead (`theme.set_visual_style {visual_type: "*", object: "title",
  property: "fontColor" | "fontSize" | "fontFamily", value}`).

## Text boxes, images, buttons and page format

The commands behind Desktop's Insert tab and the page's Format pane (the JSON
they write: [formats/pbir.md](../formats/pbir.md), "Text boxes, images, buttons and page format").

```json
{"tool": "batch", "commands": [
  {"command": "textbox.add", "params": {"page": "Overview", "x": 20, "y": 20, "paragraphs": [
    {"align": "center", "runs": [{"text": "Sales ", "bold": true, "font_size": 18},
                                 {"value": "[Total Sales]", "color": "#118DFF"}]},
    {"list": "bullet", "runs": [{"text": "Details", "url": "https://example.com/sales"}]}]}},
  {"command": "image.add", "params": {"page": "Overview", "path": "logo.png", "scaling": "fit",
                                  "x": 1100, "y": 10, "width": 160, "height": 60}},
  {"command": "button.add", "params": {"page": "Overview", "kind": "blank", "x": 20, "y": 660}},
  {"command": "icon.add", "params": {"page": "Overview", "icon": "trending-up", "theme_color": 2,
                                 "size": 40, "x": 1220, "y": 80}},
  {"command": "page.format", "params": {"page": "Overview", "background_color": "#F5F7FA",
                                    "wallpaper_color": "#E1E5EA", "size": "16:9"}}
]}
```

- `textbox.add` / `textbox.set`: a run is `{text | value, bold?, italic?, underline?,
  font_family?, font_size? (points), color?, url?}`; `value` is a measure or `Sum(T[C])`
  inserted as a dynamic value (evaluated in the visual's filters, as Desktop does). `text` is
  plain text, one paragraph per line. `textbox.set` replaces the whole text. Links are http,
  https or mailto only.
- `image.add {path | data}` / `image.set`: `data` is base64 or a `data:…;base64,` URL; at most
  16 MB; typed by content (PNG, JPEG, GIF, WebP, SVG) and decoded before it is stored as a
  `RegisteredResources` image; the same bytes are stored once; a replaced image whose file
  nothing else shows is removed. In server mode `path` is resolved under the workspace.
- `icon.add {page, icon, color? | theme_color?, size?, width?, height?, x?, y?, stroke_width?,
  alt_text?}` (Insert › Icons): an icon of the Lucide set (release 1.87.0, ISC) as an image
  visual: its SVG, with `color` (`#RRGGBB`) or the theme swatch `theme_color` (1 the foreground,
  the default; 2 and up the data colours; 0 the background) written in, `stroke_width` (0.25–6,
  default 2) and the size (`size`, default 64 px square, or `width` / `height`), is stored as a
  `RegisteredResources` image exactly as `image.add` stores an SVG file, scaled to fit, with the
  icon's name as alt text. An icon in a theme colour follows the `theme.*` commands. An unknown name fails with close matches; former names (`home`) are accepted.
  `icon.set {page, visual, icon?, color? | theme_color?, stroke_width?}` changes an inserted icon in
  place (what is not given stays; its size is the visual's).
  `icon.search {query?, limit?}` lists the icons whose name, tag, category or former-name words
  start with every word of `query`, in English or French (BIcraft's own word list, accents
  optional), best first: `{release, total, icons: [{name, categories, tags}]}`
  ([formats/icons.md](../formats/icons.md)).
- `shape_map.set_map {page, visual, path | data | builtin, country?, level?, key?, name?, remove?}`: a shape map's custom map
  (Format › Map settings › Add a map type): `data` is the TopoJSON or GeoJSON text, base64 or a
  `data:` URL; at most 16 MB, 10,000 shapes, 2 million points; stored as a `ShapeMap` item of
  `RegisteredResources` and named by the visual's `shape.map`; `remove: true` drops it. Returns
  the shape count and the first keys (ids or property values the Location values must match,
  without case). The renderer draws it offline; a legacy-layout PBIX refuses it on save (PBIP and a
  PBIR PBIX keep it). `builtin: "world_countries"` writes Natural Earth's countries (keys: the ISO
  alpha-3 id, `name`, `iso_a2`, `iso_a3`, `name_long`, `admin`, `formal_en`, `name_fr`) as the same
  ordinary custom TopoJSON map, which Desktop reads like any custom map; `builtin:
  "country_regions"` with `country` (and `level` 1 or 2) writes the regions of a country, keyed by
  ISO 3166-2 code. `key` stores the map with that property as its only key; the answer lists the
  `properties` a key can be and, in `matching`, the visual's locations that match an area or do not.
  Maps, filled maps and Azure Maps draw on an open basemap of bundled Natural Earth data without
  tiles (drawing only); countries, regions, Natural Earth's 7,342 towns and continents are placed offline by the
  column's data category, and the locations not found are named in the render's note
  ([formats/maps.md](../formats/maps.md#which-place-a-name-means)).
- `shape_map.properties {page, visual, path? | data? | builtin?, country?, level?}` reads what the areas of a
  map can be matched by before it is added, and writes nothing: `{areas, locations, properties: [{name, areas,
  values, samples, matched}]}`, `matched` the visual's locations that are one of the property's values.
  Without a map, those of the map the visual has.
- `button.add {kind}`: `left_arrow`, `right_arrow`, `reset`, `back`, `information`, `help`, `qna`,
  `bookmark`, `blank`, `apply_all_slicers`, `clear_all_slicers`, `page_navigator`,
  `bookmark_navigator`.
- `visual.set_action {type, destination?, bookmark?, url?, tooltip?, destination_field?,
  tooltip_field?, enabled_tooltip?, disabled_tooltip?}` on a button, image or
  shape: `none`, `back`, `bookmark`, `drillthrough` (to a drillthrough page), `page_navigation`,
  `qna`, `web_url`, `apply_all_slicers`, `clear_all_slicers`. `destination_field` (`[Measure]` or
  `Table[Column]`, a column read as its first value) makes the destination conditional (fx) for
  page navigation, drill through, bookmark and web URL, written in place of the literal; not with a
  fixed destination. `tooltip_field` is the conditional tooltip; `enabled_tooltip` /
  `disabled_tooltip` are a drillthrough button's tooltips ([formats/buttons.md](../formats/buttons.md)).
  `view.interact {action: "button", destination?}` runs it as a reader: navigation, Back, drill
  through (the selected data point; the button is disabled without exactly one), bookmarks,
  the slicer buttons; a web URL is returned as `url` for the front end to open; `destination` (the
  value the snapshot evaluated, `interaction.button.destination`) is taken for a conditional action
  only; Q&A actions are refused. `view.interact {action: "bookmark_deselect"}` is a bookmark
  navigator's Allow deselection (no bookmark selected). `view.interact {action: "drillthrough",
  report}` drills through to a page of another report (the snapshot's
  `interaction.drillthrough[].report`; needs `report.settings {cross_report_drillthrough: true}`)
  and answers a `cross_report` handoff without changing the session; open that file and send
  `{action: "drillthrough_apply", target, values, point, context, source}` from it there; the
  target's Back answers `cross_back {report, page}` (docs/dev/interface.md "Cross-report
  drillthrough"). `view.interact {action: "drill_down"}` without `point` drills the one point
  selected in the visual (the header's drill down on the selection, drill mode off; refused with
  none or several); `{action: "records", page, visual, point}` answers See records of the point
  under the view's state in `records`, as `visual.records` does, the state unchanged (page.html's
  menu). `{action: "rows", page, visual, offset?, limit?, search?}` answers a window of the
  visual's rows under the view's state in `rows`, as `visual.rows` does, the state unchanged
  (a server reader's scrolling and its dropdown slicer's search); with `after`, a list of slicer and filter actions, the rows as
  they would be once the reader had made them, and with `bound: true` the measures written in the visual's texts too. Button, shape and navigator states are
  formatted with `visual.format {objects: [{object, property, value, state: "hover"}]}`
  (`default`, `hover`, `press`, `selected`, `disabled`) and drawn by the readers.
- `page.format`: `background_color`, `background_transparency` (0–100), `background_image`
  (base64; `null` removes it) or `background_image_path`, `background_scaling`; the same five
  `wallpaper_*`; `size` (`16:9`, `4:3`, `letter`, `tooltip`, `custom` with `width` / `height`);
  `vertical_alignment` (`top`, `middle`).
- `page.set_display_option {page, display_option}`: View › Page view, the page's `displayOption`
  (`FitToPage`, `FitToWidth`, `ActualSize`); the canvas scales the page by it unless the status
  bar's zoom (a view setting of the window) overrides it.

Recovery: these commands are journaled as lines (`Replay::Exact`); a run that read a file
(`path`, `*_image_path`) writes a recovery copy instead, and a journal line naming a file is never
replayed ([recovery.md](../dev/recovery.md)).

## Declarative reports

`report.apply` builds or updates a report from a *spec*: the pages and visuals it should have.
It creates what is missing, updates what differs and leaves alone what already matches, so an
agent can re-run the same spec after every edit without duplicating anything. `report.check`
(or `report.apply` with `dry_run: true`) returns the plan without changing anything, and
`report.extract` returns the open report as a spec.

```json
{"pages": [
  {"key": "overview", "display_name": "Overview", "width": 1280, "height": 720,
   "layout": "grid",
   "visuals": [
     {"key": "revenue", "type": "card", "place": {"col": 0, "row": 0, "col_span": 3, "row_span": 2},
      "fields": [{"role": "Values", "field": "[Revenue]"}], "props": {"title": "Revenue"}},
     {"key": "by-category", "type": "clusteredColumnChart", "x": 320, "y": 16, "width": 600, "height": 320,
      "fields": [{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Revenue]"}]}
   ]}
 ],
 "active_page": "overview"}
```

| Item | Properties |
|---|---|
| spec | `pages: [page]`, `active_page?`: a page key of the spec or a page name |
| page | `key` or `name`; `display_name?` (a new page defaults to its key), `width?`, `height?` (new: 1280 x 720), `display_option?` (`FitToPage`, `FitToWidth`, `ActualSize`), `hidden?`, `direction?` (as `page.set_direction`; `none` removes it), `layout?` (see *Layout*), `visuals?` |
| visual | `key` or `name`; `type` (needed to create), `x?`, `y?`, `width?`, `height?`, `z?`, `place?` (see *Layout*), `hidden?`, `direction?`, `fields?: [{role, field} \| {role, raw}]`, `props?` (see *Visual properties*); existing groups are listed as `{name, group: true, x?, y?, width?, height?}` |

- **Identity.** A `key` is any string you choose (up to 200 characters). It becomes the PBIR
  name, so the same key always means the same page or visual, in every session and on every
  platform: 20 lowercase hex digits from two FNV-1a 64 hashes (different offset bases), each
  finished with the SplitMix64 mixer, of the page's `key`, or of `<page name>/<visual key>`
  for a visual. `page.add` and `visual.add` take the same optional `key`. A `name` instead
  matches an existing page or visual (exactly, then case-insensitively); `report.extract` names
  everything this way. A `name` nothing has yet creates the object under that name (letters,
  digits, `_`, `-`).
- **Omitted properties are left alone.** `fields` is the complete list of bindings
  (`[]` clears them); fields that equal the current binding at the same place are kept without a
  model lookup. A page without `visuals` keeps its visuals untouched, even with `prune`.
- **Positions.** x, y, width and height all given: that rectangle. None of them, or a `place`:
  the page `layout` places the visual (`layout::place_all`; given values then override). An
  existing visual with only some of them moves only those; a new one needs all four, none, or a
  `place`. New visuals stack above the page's others (z and tab order + 1000).
- **Page order.** Listed pages take the slots listed pages occupy, in spec order; new pages go
  after the existing ones; unlisted pages keep their place.
- **prune.** `true` (or `"visuals"`) removes the visuals of listed pages that the spec does not
  list (a group holding a listed visual is kept); `"all"` also removes unlisted pages. The active
  page moves to the first page when it is removed.
- **All or nothing.** Every check (spec shape, fields against the model, visual types, roles,
  duplicate keys and display names, placement, `props`) runs before the report is touched; any
  error fails `report.apply` with the first problems in its message, and `report.check` lists them
  all as `{at, message}` with `at` a path such as `spec.pages[0].visuals[2].fields[1]`. Limits:
  2,000 pages, 2,000 visuals per page, 100,000 visuals per spec.
- **Results.** `change_count`, `changes` (`{action: create | update | remove | reorder |
  set_active, kind: page | visual | pages | report, page, visual?, key?, properties?}`),
  `summary` counts, `warnings`, `ids` (every key with its page and visual names) and `installed` (the
  packages of BIcraft's own visuals it embedded). A no-op
  apply leaves the report and its unsaved-changes flag exactly as they were.

## Typical agent workflow

1. **Open** an existing model with `open_file {path}`, or start one with `new_model {name}`.
2. **Inspect** it: `inspect_file`, then `model_summary` for the names to reference in DAX.
3. **Edit**: `import_table` for data, `add_date_table` for time intelligence, `add_column`,
   `add_measure`, `set_measure`, `add_relationship`, `set_relationship`, or any command through
   `run_command` (`list_commands {filter}` gives its parameters). Check a draft expression first with `validate_dax {expression,
   table}`; it changes nothing.
4. **Validate** the whole model with `validate_model` and fix whatever an edit reported in `broken`.
   For reports: `new_report {pages}` or `report_summary`, then `add_page`, `add_visual`, `bind_field`,
   `validate_report`, and `render_page` to look at them. A new model's visuals read its imported rows
   and its calculated tables (a date table) at once; queries of outside sources need `refresh_model`.
5. **Save**: `save` for the open project, PBIX, PBIT or `model.bim`; `save_as {path:
   "out/Sales.pbip"}` or `new_project {dir, name}` for a new model or to turn a PBIX/PBIT into a
   project; `save_as` to a `.pbit`/`.pbix`, or `convert {from, to}`, for the other conversions.

```json
{"command": "measure.add", "params": {"table": "Sales", "name": "Margin %",
  "expression": "DIVIDE([Margin], [Revenue])", "format_string": "0.0%"}}
```

```json
{"command": "visual.add", "params": {"page": "Overview", "visual_type": "clusteredColumnChart",
  "x": 40, "y": 40, "width": 600, "height": 320,
  "fields": [{"role": "Category", "field": "Product[Category]"},
             {"role": "Y", "field": "[Margin]"}]}}
```

The same session from the command line:

```sh
bicraft-cli run --open Sales.pbip \
  --cmd 'measure.add={"table":"Sales","name":"Margin %","expression":"DIVIDE([Margin], [Revenue])"}' \
  --save
bicraft-cli new-project out Shop --open model.bim --format tmdl
bicraft-cli validate-report Sales.pbip   # exit 0 valid, 1 invalid, 2 unreadable; --values evaluates the visuals
bicraft-cli dax-query Sales.pbix "EVALUATE SUMMARIZECOLUMNS('Date'[Year], \"Sales\", [Revenue])"
```

To check one formula or query without writing it anywhere:

```sh
bicraft-cli validate-dax "DIVIDE([Margin], [Revenue])" --model Sales.pbip
bicraft-cli validate-dax-query "EVALUATE TOPN(10, Sales)" --model Sales.pbip
bicraft-cli validate-m "List.Sum({1, 2, 3})"
```

`bicraft-cli help` lists every subcommand with its options.

Long edits do not fit on a command line (Windows caps one at 32,767 characters): put the steps in a
file, a JSON array of `{command, params, name?}` (the `commands` of the MCP `batch` tool;
`{"commands": [...]}` is accepted too; a step's `params` may use earlier results, see "Steps that
use earlier results"), and pass it with `--file` (alias `--cmd-file`; `-` reads stdin). The
steps run after any `--cmd`, in order, with the same rules as `batch`: atomic unless
`--no-atomic`, `--save` adds `file.save` at the end.

```sh
bicraft-cli run --open Sales.pbip --file commands.json --save
```

## Live viewer

A read-only web page that shows what is being built while an agent works: pages at their real
size with each visual at its position (type, title, bound fields, validation issues), the model
(tables, measures, relationships) and the validation results. The common visuals (cards,
charts, tables and matrices, slicers, maps) are drawn with the report theme and with data from the
file's VertiPaq storage or BIcraft's DAX evaluator. Editing stays in MCP and the CLI; the page
is a report reader (slicers, cross-filtering and highlighting, drill, navigation: `view.interact`,
[interface.md](../dev/interface.md#what-a-reader-does-on-a-page) "Interactions"), which never changes the model, the report or
the files; `--read-only` turns it off. Since 2026-12-23 the page is the app in the browser
([webui.md](webui.md#the-page-of-bicraft-cli-view)); `--ui html` gives the HTML page it replaced, until
0.17.0. The server listens on `127.0.0.1` only.

```sh
bicraft-cli mcp --view [--view-port N] [--open] [--lang TAG] [--no-open-button] [--read-only] [--ui html|egui]   # MCP server + viewer of the MCP session
bicraft-cli view Sales.pbip [--port N] [--open] [--data-root DIR] [--lang TAG] [--culture NAME] [--as-of YYYY-MM-DD] [--cache-abf CACHE.abf] [--no-open-button] [--read-only] [--ui html|egui]   # viewer of a file or project on disk
```

- `mcp --view` publishes a snapshot after every `tools/call`, including failed ones, so the page
  shows the last command and its error. A snapshot computes visual data for a bounded time; while
  visuals still wait for theirs, the server keeps republishing between calls (stdin is read on its
  own thread, so a tool call is handled as soon as the snapshot in progress ends; `bicraft_mcp::
  serve_with_idle`, `Server::with_idle`). The URL is printed on **stderr**, because stdout is the MCP
  channel. Without a port, the OS picks a free one. `--open` launches the default browser.
  `--view-port`, `--open`, `--lang`, `--no-open-button`, `--read-only` and `--ui` imply `--view`. `--lang fr-FR` writes the generated visual
  text (auto titles, "(Blank)", "Total"…) in that UI language, like `view.set_language`.
  The page's clicks (`POST /api/interact`, the checks of view-snapshot.md "Route") are answered
  between tool calls: the idle hook stays armed while the reader is on and runs each click as
  `view.interact` on the MCP session, one at a time with the tool calls (a click waits at most one
  poll, about 150 ms, or for the tool call in progress). The reader state is the session's, as in
  the app: the agent's `view.interactions`, Export data, See records and bookmark capture see it,
  `view.interact {action: "reset"}` drops it.
- `view PATH` opens a PBIX, PBIT, PBIP project or `model.bim` and re-reads it when it changes on
  disk, whoever wrote it (`bicraft-cli run --save`, scripts, a Desktop save). It polls modification
  times and waits until the files have been quiet for about 300 ms. For a project it watches only
  the model and report files: `.tmdl`, `.bim`, `.json`, `.pbir`, `.pbism`, `.pbip`, `.platform`.
  It never looks in `.pbi/` and caps the number of files. If a re-read fails (for example on a
  half-written file), the page keeps the last good state and shows the error. It opens on the
  page and the values the report last showed, while its data loads. Stop it with Ctrl+C: it keeps what was last
  shown for the next opening (a second at most) and ends with exit code 130.
  A cross-report drillthrough from the page (its data point menu's Drill through to another
  report's page) opens that report in the viewer's session, applies the handoff
  (`drillthrough_apply`) and watches that file from then on; the answer carries `followed:
  {report, page, dropped_filters}`, or `follow_error`. The target's Back returns the same way,
  only to a report the viewer drilled through from. `mcp --view` leaves the agent's session as it
  is: the page names the report to open.
- The page gets its data from `GET /api/state` and `GET /api/events` (server-sent events). The JSON
  is the snapshot described in [interface.md](../dev/interface.md#the-snapshot), and `revision` goes up by one
  for each command that changed the session. A snapshot is built after every command and stays
  under about 50 ms, even for a 100-page report. To keep it that fast, PBIR schema checks are left
  out of a snapshot when the report has more than 100 visuals (`validation.report.schema_checked:
  false`). Field and structure checks always run, and `validate_report` always checks the schemas.
- **Open in Power BI Desktop.** The page's title row has a button that opens the session's saved file
  (the `.pbix`/`.pbit`, or the project's `.pbip` file, also when a folder was opened) with the
  operating system's default application: `explorer.exe` on Windows, `open` on macOS, `xdg-open`
  on Linux, without a shell. It is a convenience run on an explicit click; BIcraft never needs
  Desktop. The button is disabled when nothing is saved yet (a new model, a `model.bim`), and shows
  a warning dot when the session has unsaved edits (`mcp --view` after editing tools): the opened
  file does not contain them until `save`. Errors (no application registered for `.pbix`, file
  gone) appear next to the button. `--no-open-button` removes it. The same action is the
  `file.open_in_desktop` command. Security: the page sends `POST /api/open-in-desktop` with no
  body; the server opens only the file of its own session (set on every publish), only a `.pbix`,
  `.pbit` or `.pbip` that exists, and requires the per-run random token it embedded in the page
  (`X-Bicraft-Token`), a localhost `Host`, and, when present, an `Origin` equal to its own and
  `Sec-Fetch-Site: same-origin`; at most one launch every 3 s. See <!-- perf-guard: ok (a cooldown) -->
  [interface.md](../dev/interface.md#open-in-power-bi-desktop) *Open in Power BI Desktop*.

To make an MCP client start the viewer, add `--view` to the server's arguments, e.g.
`"args": ["mcp", "--view", "--view-port", "8765"]`. Then open `http://127.0.0.1:8765/`.

## Document views (`bicraft-cli serve`)

On `bicraft-cli serve`, a workspace has one session at `/w/<id>/mcp`. A **document view** is a
private session of its own on one workspace file, beside it: the browser app opens one per
document tab ([interface.md](../dev/interface.md#document-tabs-in-the-browser), "Document tabs"), and any client holding credentials can.

| Request | Effect |
|---|---|
| `POST /w/<id>/view/api/session` with `{"file": "reports/Sales.pbix"}` (optional `data_root`, `cache_abf`; `Content-Type: application/json`) | opens the view: `{version, view, token, access, file, limits}`. Without a body, the page's view as before (it follows the workspace's session) |
| `POST /w/<id>/mcp/view/<view>` with `X-Bicraft-Token: <token>` | the MCP endpoint on the view's session: the same tools, headers and checks as `/w/<id>/mcp` |
| `GET …/view/api/state?v=<view>`, `…/api/events?v=`, `…/api/asset/<id>?v=`, `POST …/api/interact?v=` | the view's snapshot, event stream, images and interactions, as a page's view |
| `POST /w/<id>/view/api/close?v=<view>` with the token | closes the view now (its session with it; unsaved edits are lost, or kept in the recovery journal with `--recovery-dir`). The browser app sends it when a tab closes and, for every tab, when its page goes (`pagehide`) |

- **Who.** The view belongs to the identity that opened it (another one gets 404) and is opened
  with bearer or proxy credentials, never the viewer's login cookie; a browser's `Origin` and
  `Sec-Fetch-Site` must say the server's page. An **editor**'s view has a session of its own,
  opened on the file, edited and saved on its own; its edits reach no other session, and its
  snapshot shows `view.session: "view"`. A **reader**'s view reads the file's saved state (the
  clean workspace session, unless another session wrote the file since it read it, or the shared
  read-only copy, as readers' calls do) and runs read
  commands only; a reader's `file.open` on its view changes the file that view reads.
- **Saves.** `expected_revision` works per view (each session has its own revisions, which never
  repeat). Every session of the server, the workspace's included, is held to a **per-file
  check**: each save through the server is a new revision of that file, and a `file.save` (alone or
  in a `batch`) by a session that read an older revision is refused with a tool error, **nothing
  written**: `{"code": "file_conflict", "file", "file_revision", "read_revision"}`. Bring in what the
  other session saved beside the unsaved edits (`file.take_changes`) and save again, save under
  another name (`file.save_as`) or reopen the file (`file.open`, which drops this session's unsaved
  edits) to go on. An upload over a file a view has unsaved edits to merges them: the upload is
  the view's new base and its edits replay on top from its recovery journal, stopping at the first
  that fails, the rest kept for recovery ([recovery.md](../dev/recovery.md), "Rebasing onto a new file");
  409 when they cannot be merged (no `--recovery-dir`) or with `X-Bicraft-Merge: F`. Over a clean
  one, the view reopens the new file.
- **Limits.** At most `--max-views-per-user` views per identity over the server (default 8, the
  app's tab cap) and `--max-views` per workspace (default 32), both in every snapshot
  (`view.limits`) and in the answer above. At a cap, the caller's least recently used view with no
  event stream and no unsaved edit closes to make room (on a full workspace, also another
  identity's unused for a minute); otherwise **429** with the limit in words. A new view needs
  memory: above `--ready-memory-percent` (90 % by default) of `BICRAFT_MEMORY_LIMIT`, **503**; each
  view's session counts against the process-wide memory pool like any session. A view without a
  request or an open event stream for `--view-idle` seconds (default 1800) closes; one with unsaved
  edits is kept four times as long, then closed without saving (logged). Views are dropped at
  shutdown without saving (the drain report lists their workspaces as unsaved). With
  `--recovery-dir`, those unsaved edits stay in the view's recovery journal (logged as "kept for
  recovery"): when the same identity opens the file again, `recovery.list` and the snapshot's
  `recovery.offers` show them and `recovery.apply` replays them ([recovery.md](../dev/recovery.md)).
  `view.limits` also says `recovery` (journals kept) and `autosave` (`--allow-autosave`).
- **Metrics and deployment.** `/metrics` has `bicraft_document_views_open{mode="edit"|"read"}`,
  `bicraft_document_views_max` and the journals kept (`bicraft_recovery_journals`); the Helm chart
  and the controller set the three flags ([kubernetes.md](kubernetes.md), "Viewer").

## UI control channel (`bicraft-cli serve --viewer-control`)

Not an MCP tool: the desktop's control channel
([interface.md](../dev/interface.md#control-channel-in-the-browser), "Control channel") relayed by the server to an editor's own browser
app page, so an agent that edits over MCP can also drive and screenshot the window a person
looks at. `POST /w/<id>/view/api/control[?v=<view>]` with the editor's credential and
`X-Bicraft-Control: <control token>`; `GET` the same route lists the caller's views, a page's
and the document views it opened (`?v=` of one runs the request in that file's tab).
`bicraft-cli ui --serve --workspace ID METHOD [PARAMS]` is the client. Flags, token file, routes,
caps and the security model: [web-deployment.md](web-deployment.md), "UI control channel".

## Errors

A successful tool result carries its answer twice: as `structuredContent` and as the text content,
which holds the same JSON in compact form. On stdio, the rows of a query are written as that text while
they are read; a server's HTTP replies and batches build the values first.

- **Protocol errors** are JSON-RPC errors: `-32700` parse error (also for lines over 64 MiB or not
  UTF-8), `-32600` invalid request, `-32601` unknown method, `-32602` unknown tool or arguments that
  are not an object.
- **Tool errors** are results with `isError: true`. The text content is the message and
  `structuredContent` is `{"error": message}`. They cover failed commands (no model open, unknown
  table, invalid DAX without `force`, existing target on save…) and bad arguments. A failed command
  leaves the session exactly as it was. The message is the one the app and the command line give: a name
  that does not exist comes with the closest one (`did you mean`) or the first that do, except under
  model roles, and a fault of BIcraft's own starts with `internal error in`.
- A failed `batch` step returns `{error, failed_index, failed_command, rolled_back, results}`. With
  `atomic` (the default) the steps before it are rolled back; with `"atomic": false` they stay applied.
- An invalid expression given to `validate_dax` is *not* a tool error: it returns `valid: false`
  with its diagnostics.
- `save` on a PBIX fails, and writes nothing, when a structural edit needs data BIcraft cannot
  compute exactly (a new import table over an M connector, a data column added to an existing table whose
  query no longer returns the stored rows, DAX the evaluator does not cover) or the stored rows follow what
  changed (the model's culture or collation); the error gives the reason (`pbix-package.md` §8). A
  calculated column that only reads what changed and cannot be computed again keeps its values, said in
  `warnings`. It also fails when the report has edits its
  legacy `Report/Layout` cannot carry; use `save_as` with a `.pbip` path.
- Report tools on a file without a readable report fail with the reason (`report_error`), and say
  how to start one.
