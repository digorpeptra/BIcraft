# MCP server

`bicraft-cli mcp` lets an AI agent work on Power BI files: open them, read the model, write measures, add visuals, check the result,
save. It speaks the Model Context Protocol, which Claude, VS Code, Cursor, Codex and others know. Every tool does what a button of the
app does. To see an agent build a report first, read [the guide](../guide/agent.md).

- [Connect](#connect)
- [A first exchange](#a-first-exchange)
- [The tools](#the-tools)
- [Find a command](#find-a-command)
- [Several commands at once](#several-commands-at-once)
- [Fields, roles and looks](#fields-roles-and-looks)
- [Build a whole report](#build-a-whole-report)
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
the project's folder instead of yours; Claude Desktop has no such place. It changes the BIcraft entry only, keeps a copy of the file
(`.bicraft.bak`), and writes nothing at all when a file does not parse. `bicraft-cli setup uninstall` takes the entry back. Close
Claude Desktop before.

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

The same text for all of them is in [every command](commands.md): keep it for looking things up, it is long. Each command's button is
in [the buttons](commands-ui.md).

Some that are hard to guess:

| To | Commands |
|---|---|
| list pages with their visuals, the values of a column, the queries kept with the file | `report.summary`, `column.values`, `dax.queries` |
| Power Query: parameters, functions, what a nested column holds | `parameter.list`, `query.convert_parameter`, `query.functions`, `query.expand_columns`, `query.extract_previous`, `expression.remove`, `query.diagnostics`; folders: `query_group.rename`, `query_group.order`, `query_group.remove` |
| keep a look for other reports; one for each value of a column | `identity.save`, `identity.export`, `identity.delete`; `column.value_styles` |
| a calculation group, an annotation, the phone layout, a bug report | `calculation_group.remove`, `calculation_item.remove`; `table.set_annotation`, `column.set_annotation`, `measure.set_annotation`; `visual.mobile_remove_all`; `about.diagnostics` |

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

`edit.undo` takes back a step, and `edit.redo` makes it again; a saved file stays saved. A rename (`table.rename`, `column.rename`,
`measure.rename`) is followed in every formula, and in the pages with `"update_report": true`. What a formula still uses is not
removed, unless you say `"force": true`; so is a wrong formula refused.

## Fields, roles and looks

**A field** is a text: `Sales[Region]`, `[Margin]`, or a column added up, `Sum(Sales[Amount])` (also `Avg`, `Min`, `Max`, `Count` for
distinct values, `CountNonNull`, `Median`, `StandardDeviation`, `Variance`). Write `'Order Lines'[Qty]` when the table's name has a
space.

**A role** is the place of a field in a visual. `visual.options {"visual_type": "lineChart"}` tells those of a type, and the settings
it has. The usual ones:

| Visual | Roles |
|---|---|
| `clusteredColumnChart`, `barChart`, `lineChart` and their like | `Category` (the axis), `Y`, `Series` (the legend, then one `Y` only), `Rows` (small multiples) |
| `pieChart`, `donutChart` | `Category`, `Y` |
| `card`; `cardVisual`, the newer one | `Values`, a single figure; `Data`, several |
| `tableEx` (table), `slicer` | `Values` |
| `pivotTable` (matrix) | `Rows`, `Columns`, `Values` |
| `scatterChart` | `Category`, `X`, `Y`, `Size`, `Series` |

**The look** has a command a subject; `null` takes a setting away, and what you do not name stays. `visual.props` reads what a visual
has.

| To | Command |
|---|---|
| title, border, legend, labels, any setting | `visual.set_title`, `visual.format` (its `objects` reaches every setting `visual.options` lists) |
| sort, filter | `visual.set_sort`, `visual.filter`; for a page or the report `page.filter`, `report.filter`; `filter.move` takes a filter from one of these to another |
| the colour of a series or of one value | `visual.series`: `{"colors": {"[Margin]": "#118DFF", "Product[Category]=Home": "#E66C37"}}` |
| colours by rules, icons, data bars | `visual.conditional`; days across and hours down by colour: `visual.heat_grid`, alone |
| axes, average and trend lines, small multiples | `visual.axis`, `visual.analytics`, `visual.small_multiples` |
| the whole report | `theme.set`, `theme.customize`; `theme.from_visual` gives every visual of a type the look of one |

A setting that does not exist is refused, with the closest one that does.

## Build a whole report

`report.apply` takes a description of the pages and makes the report match it. Change the description and send it again: only what
differs changes, nothing is doubled.

```json
{"command": "report.apply", "params": {"spec": {"pages": [
  {"key": "sales", "display_name": "Sales by category", "width": 1280, "height": 720, "layout": "grid", "visuals": [
    {"key": "revenue", "type": "card", "place": {"col": 0, "row": 0, "col_span": 3, "row_span": 2},
     "fields": [{"role": "Values", "field": "[Revenue]"}], "props": {"title": "Revenue"}},
    {"key": "by-category", "type": "clusteredColumnChart", "place": {"col": 0, "row": 2, "col_span": 12, "row_span": 6},
     "fields": [{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Margin]"}],
     "props": {"sort": {"field": "[Margin]", "direction": "desc"}, "format": {"data_labels": true}}}
  ]}], "active_page": "sales"}}}
```

- **`key`** is any word of yours: the same key is always the same page or visual. `name` points at one that exists; `report.extract`
  gives the open report written so.
- **Places.** `x`, `y`, `width` and `height` together, or none: then the page's `layout` puts the visual. `"shelf"` (at first) fills
  rows from left to right, `"grid"` has 12 columns and 8 rows; `place` says the cells of a grid, or on a shelf a size such as
  `{"width": "50%"}`.
- **`props`** has a key a subject: `title`, `sort`, `filters` (a list, each as `visual.filter`), `format` (as `visual.format`),
  `series` and `colors` (as `visual.series`), `conditional` (a list, each as `visual.conditional`), `axes`
  (`{"x": …, "y": …, "y2": …}`, each as `visual.axis`), `analytics` (as its `lines`), `small_multiples`, `tooltip_page`.
- **What you leave out stays.** But `fields`, `filters` and `analytics` are whole lists. `"prune": true` removes the visuals you did
  not list from the pages you did; `"all"` removes the other pages too.
- **All or nothing.** One mistake changes nothing. `report.check` lists them all, each with its place
  (`spec.pages[0].visuals[1].fields[0]`), and what would change.

## Check before saying it is done

| Check | Finds |
|---|---|
| `validate_dax` | a formula that is wrong, before it is written anywhere |
| `validate_model` | formulas and references that no longer hold, totals that would be false; `model.validate {values: true}` also measures that give an error, shown or not |
| `perf.measures` | how long each measure takes, why, and what to write instead |
| `validate_report` | fields that do not exist, broken bookmarks |
| `model.analyze` | bad practice, by Microsoft's rules and yours |
| `render_page` | what the eye sees: read the picture |
| `evaluate_dax_query` | the figure itself: compare it with one you know |

A function BIcraft does not compute is an error that names it, never a made-up figure.

## Data

- **Files**: a query reads a CSV or a workbook only in the folder given as `data_root`; without one it reads none.
- **Databases and the web**: only for the kinds named in `allow_connectors`, `["postgresql"]` for instance. `source.navigate` lists
  the tables of one, with the query of each; `source.load` adds those you choose.
- `refresh_model` runs the queries again, all or nothing: `{"allow_connectors": ["postgresql"], "data_root": "data"}`.
- `evaluate_dax_query` gives 10,000 rows for a question unless `max_rows` says more (1,000,000 at most), and stops after 30 seconds
  unless `timeout_ms` says more (10 minutes at most).

### Credentials

Never put a password in a file or in a query. Give it with `source.credentials` for the session, or in the variables of the program
before it starts. [Every command](commands.md) says under `source.credentials` what each kind takes.

| Kinds | Variables |
|---|---|
| `sqlserver`, `postgresql`, `mysql`, `mariadb`, `oracle`, `db2`, `informix`, `saphana`, `clickhouse`, `vertica`, `exasol`, `netezza`, `starburst`, `spark`, `impala`, `hivellap`, `azurehivellap`, `datavirtuality`, `activedirectory`, `elasticsearch`, `opensearch`, `analysisservices`, `atscale` | `BICRAFT_POSTGRESQL_USER` and `BICRAFT_POSTGRESQL_PASSWORD`, with the kind in capitals |
| `databricks`, `snowflake`, `bigquery`, `kusto`, `salesforce`, `smartsheet` | `BICRAFT_DATABRICKS_TOKEN`, with the kind in capitals. Snowflake also takes `BICRAFT_SNOWFLAKE_USER` and `BICRAFT_SNOWFLAKE_PRIVATE_KEY_FILE`, the path of a PEM key that is not encrypted |
| `googlesheets`, `googleanalytics`, `deltasharing`, `resourcegraph` (also for `costmanagement`, and the lists of `synapse`) | `BICRAFT_GOOGLE_SHEETS_TOKEN`, `BICRAFT_GOOGLE_ANALYTICS_TOKEN`, `BICRAFT_DELTA_SHARING_TOKEN`, `BICRAFT_RESOURCE_GRAPH_TOKEN` |
| `azurestorage`, `cosmosdb` | `BICRAFT_AZURE_STORAGE_KEY`, `BICRAFT_COSMOSDB_KEY` |
| `amazons3`, `amazonathena` | `BICRAFT_AMAZON_S3_ACCESS_KEY_ID` and `…_SECRET_ACCESS_KEY`; `BICRAFT_AMAZON_ATHENA_…` |
| `web`, `odata`, `sharepoint`, `hdfs`, `fhir` | none: `source.credentials` with the address. `sdmx` asks for nothing |

A company's Microsoft account signs in with `source.sign_in` ([how](../guide/sign-in.md)). Some sources go by a neighbour's kind:
Redshift by `postgresql`, SingleStore by `mysql`, Dataverse by `sqlserver`.

## When something fails

- A command that fails is an answer with `isError: true` and a message that says what to do; a name almost right comes with the
  closest one. The file is as before.
- An error in a Power Query query comes with the step it starts at, the value read there and a repair to try.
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
nothing runs, and the answer is `revision_conflict` with the new number. To write back a list you read before (a role's filter, a TMDL script),
give that number as `read_revision` in the command's `params` instead: what others changed since stays, and only a change of the same thing
is refused. To work apart, an agent can have
[a session of its own on a file](../dev/mcp.md#document-views).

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
- In a program that only sends its questions and closes, a long question is cut one second later: keep the input open until the
  answer.

How it is made: [the page for developers](../dev/mcp.md).
