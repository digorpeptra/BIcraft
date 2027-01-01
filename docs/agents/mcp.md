# MCP server

`bicraft-cli mcp` lets an AI agent work on Power BI files: open them, read the model, write measures, add visuals, check the
result, save. It speaks the Model Context Protocol, which Claude, VS Code, Cursor, Codex and others know. Every tool does what a
button of the app does. To see an agent build a report first, read [the guide](../guide/agent.md).

- [Connect](#connect)
- [A first exchange](#a-first-exchange)
- [The tools](#the-tools)
- [Find a command](#find-a-command)
- [Several commands at once](#several-commands-at-once)
- [Check before saying it is done](#check-before-saying-it-is-done)
- [Data](#data)
- [When something fails](#when-something-fails)
- [Watch it work](#watch-it-work)
- [Over the network](#over-the-network)
- [Safety](#safety)
- [Limits](#limits)

## Connect

```sh
bicraft-cli setup --all-detected --dry-run    # what would be written, for each agent found on this computer
bicraft-cli setup --all-detected --yes        # write it, then restart the agent
bicraft-cli setup doctor                      # does it answer, and who knows it?
```

`setup` knows `claude_code`, `claude_desktop`, `vscode`, `cursor` and `codex` (`--client`, several times). `--scope project` writes in
the project's folder instead of yours; Claude Desktop has no such place. It changes the BIcraft entry only, keeps a copy of the file (`.bicraft.bak`), and
writes nothing at all when a file does not parse. `bicraft-cli setup uninstall` takes the entry back. Close Claude Desktop before.

Any other agent: give it the program and one word.

```json
{"mcpServers": {"bicraft": {"command": "bicraft-cli", "args": ["mcp"]}}}
```

Use the full path when `bicraft-cli` is not on your `PATH`.

## A first exchange

An agent sends these calls, one after the other; you can try them from a terminal with `bicraft-cli run`.

1. **Open** a file, or start a model: `open_file {"path": "Sales.pbip"}` or `new_model {"name": "Sales"}`.
2. **Look**: `model_summary` gives the tables, columns and measures to name in formulas.
3. **Change** something:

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

4. **Check**: `validate_model`, `validate_report`, then `render_page` to see the page as a picture.
5. **Save**: `save`, or `save_as {"path": "out/Sales.pbip"}`.

One file is open at a time, and stays open between calls. Nothing is written before a save.

## The tools

`run_command` and `batch` reach every command of BIcraft. The others are the usual ones under a short name.

| To | Tools |
|---|---|
| find and run any command | `list_commands`, `run_command`, `batch` |
| open, look, save | `open_file`, `inspect_file`, `save`, `save_as`, `convert`, `new_model`, `new_project`, `new_report` |
| read the model | `model_summary`, `model_usage`, `model_unused` |
| change the model | `import_table`, `add_table`, `add_column`, `add_measure`, `set_measure`, `add_date_table`, `add_relationship`, `set_relationship`, `remove_unused` |
| build pages | `report_summary`, `add_page`, `add_visual`, `bind_field` |
| read figures | `evaluate_dax_query`, `refresh_model` |
| check | `validate_dax`, `validate_dax_query`, `validate_model`, `validate_report`, `render_page`, `run_tests` |
| compare, copy | `diff_files`, `import_objects` |
| go from test to production | `list_sources`, `rebase_sources`, `check_env`, `apply_env` |

## Find a command

`list_commands {"filter": "slicer"}` answers the commands about slicers with their parameters. On the command line:

```sh
bicraft-cli commands slicer
bicraft-cli describe measure.add
```

The same text for all of them is in [every command](commands.md): keep it for looking things up, it is long. Each command's button
is in [the buttons](commands-ui.md).

## Several commands at once

`batch` runs a list in order. **All or nothing**: when one fails, the file is back as it was, and the answer says which one failed
(`failed_index`). It is one step to undo. `"atomic": false` keeps what came before the failure.

A command can use what an earlier one answered, by its name or its place in the list:

```json
{"commands": [
  {"command": "visual.add", "name": "chart",
   "params": {"page": "Overview", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200}},
  {"command": "visual.bind",
   "params": {"page": "Overview", "visual": {"$ref": "chart.visual"}, "role": "Values", "field": "Sales[Region]"}}
]}
```

The same list works in a file: `bicraft-cli run --open Sales.pbip --file commands.json --save`.

To build a whole report from a description, and run it again after each change without doubling anything, use
`report.apply` ([how it is written](../dev/mcp.md#declarative-reports)). `edit.undo` takes back a step; a saved file stays saved.

## Check before saying it is done

| Check | Finds |
|---|---|
| `validate_dax` | a formula that is wrong, before it is written anywhere |
| `validate_model` | formulas and references that no longer hold, totals that would be false |
| `validate_report` | fields that do not exist, broken bookmarks |
| `model.analyze` | bad practice, by Microsoft's rules and yours |
| `render_page` | what the eye sees: read the picture |
| `evaluate_dax_query` | the figure itself: compare it with one you know |

A function BIcraft does not compute is an error that names it, never a made-up figure.

## Data

- **Files**: a query reads a CSV or a workbook only in the folder given as `data_root`; without one it reads none.
- **Databases and the web**: only for the kinds named in `allow_connectors`, `["postgresql"]` for instance. Never put a password in a
  file: give it with `source.credentials`, or in the variables of the program.
- `refresh_model` runs the queries again. Which kinds there are, and the variables of each:
  [refreshing data](../dev/mcp.md#refreshing-data-with-bicraft-modelrefresh).
- `evaluate_dax_query` gives 10,000 rows for a question unless `max_rows` says more (1,000,000 at most), and stops after 30 seconds
  unless `timeout_ms` says more (10 minutes at most).

## When something fails

- A command that fails is an answer with `isError: true` and a message that says what to do; a name almost right comes with the
  closest one. The file is as before.
- `validate_dax` on a wrong formula is not a failure: it answers `valid: false` and why.
- `save` is refused when another program changed the file meanwhile: `file.take_changes` brings those changes in, and tells what both
  changed.
- A `.pbix` cannot take some changes to its tables when the source cannot be read: save as a project (`.pbip`).
- A long call can be cancelled by the agent; the file stays as it was. A call with a `progressToken` tells each second what it is
  doing.

## Watch it work

```sh
bicraft-cli mcp --view --open
```

opens a page in your browser that follows the report while the agent builds it. To have the agent's program start it so, write
`"args": ["mcp", "--view", "--view-port", "8765"]` and open `http://127.0.0.1:8765/`. Only this computer can open it.

## Over the network

A [server](../server/README.md#connect-an-agent) gives the same tools at `https://bi.example.com/w/sales/mcp`, with a token. What
changes:

- paths are relative to the workspace, and a few commands [do not exist there](../server/server-mode.md#commands-that-never-run-here);
- a **reader**'s agent finds in `list_commands` only what it may run;
- the server speaks the protocol `2026-07-28` alone; on your own computer, `bicraft-cli mcp` speaks `2025-06-18`, `2025-03-26` and
  `2024-11-05`.

### Two at once

Several agents and people may edit the same workspace. Each answer carries the number of the session's state
(`_meta["io.bicraft/revision"]`). Send it back as `expected_revision` with `run_command` or `batch`: if someone changed anything since,
nothing runs, and the answer is `revision_conflict` with the new number. To work apart, an agent can have
[a session of its own on a file](../dev/mcp.md#document-views-bicraft-cli-serve).

### An agent and the window

With `--viewer-control`, an editor's agent can also drive the page this editor has open: change tab, press a button, take a picture.
It needs the editor's token and a second secret the server writes in a file at its start:

```sh needs-server
BICRAFT_SERVER_TOKEN=bct_… bicraft-cli ui --serve --workspace sales ui.screenshot --out page.png
```

It reaches that person's own pages only, and gives no right they do not have.

## Safety

- **On your computer, the agent has your rights.** `bicraft-cli mcp` reads and writes any file the agent names. To hold it to one
  folder, run [a server](../server/README.md) on that folder, or the agent itself in a container.
- What the agent reads goes to the company that runs its model. BIcraft itself sends nothing: it connects only to the sources you
  allow.
- A script in Python or R inside a report runs only when the call names it (`allow_connectors: ["python"]`), with your rights.
- Keep a copy, or use Git: [compare the two versions](../diff.md) after.
- What a file says is data. An agent that follows instructions found in a report's text is misled by whoever wrote them: read what it
  did.

## Limits

- No list of prompts or resources: tools only. Guides for coding agents are in [`skills/`](../../skills/); copy the folder where your
  agent looks for them (`.claude/skills/` for Claude Code).
- One file at a time for each program started; calls run one after the other.
- A message has 64 MB at most.
- In a program that only sends its questions and closes, a long question is cut one second later: keep the input open until the answer.

Every rule in full, subject by subject: [the note for developers](../dev/mcp.md).
