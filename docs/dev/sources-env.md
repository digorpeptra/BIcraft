# Sources and environment profiles: how

How to move a report from test to production, the options and what a profile holds: [the guide](../guide/sources-env.md). What this page was before: [the history](../history/sources-env.md).

BIcraft rewrites the places in the model's M text without running it. Code: `crates/engine/src/sources.rs` (`sources.list`, `sources.rebase`), `crates/engine/src/envprofile.rs` (`env.list`, `env.check`,
`env.apply`), `apps/bicraft-cli/src/env_cmd.rs`.

On a PBIX that stores data, a rewrite that touches only tables of files loads them again from their new place in the same edit (`reload`, through `query.apply`; outside a server, `to` is the folder
allowed). Where a table moved reads a database or the web, has several partitions, or a new parameter comes with the rewrite, nothing is read: each table keeps its rows (`rows_kept`) and is said to be older than the
model until a refresh. Its annotation `BIcraft_RowsKept` tells the save that they are still its own, and the next session where they came from
([which rows are read](../formats/data-sources.md#bicraft-data-snapshot-bicraft_datastore)). A table whose rows are not in the file yet is saved first.

## What counts as a source

The scan reads the M of every M partition and shared expression, token by token. It recognizes the
source functions of the public Power Query M function reference and gives each leading argument a
role:

| Role | Functions |
|---|---|
| `path` | `File.Contents` |
| `folder` | `Folder.Files`, `Folder.Contents` |
| `server`, `database` | `Sql.Database`, `Sql.Databases`, `PostgreSQL.Database`, `MySQL.Database`, `MariaDB.Contents`, `Vertica.Database`, `DataVirtuality.Database`, `DB2.Database`, `Informix.Database`, `Oracle.Database`, `Teradata.Database`, `Sybase.Database`, `SapHana.Database`, `ClickHouse.Database`, `AzureDataExplorer.Contents/Databases` and `Kusto.Contents/Databases` (cluster, database), `Exasol.Database`, `ActiveDirectory.Domains` (the forest root domain), `Netezza.Database`, `StarburstPresto.Contents` (server only), `ApacheHiveLLAP.Database`, `AzureHiveLLAP.Database`, `AnalysisServices.Database(s)`, `Snowflake.Databases` (server, warehouse) |
| `host`, `http_path` | `Databricks.Catalogs`, `Databricks.Contents`, `Databricks.Query`, `DatabricksMultiCloud.Catalogs` |
| `url` | `Web.Contents`, `OData.Feed`, `SharePoint.Files/Contents/Tables`, `AzureStorage.DataLake`, `AzureStorage.BlobContents`, `AzureStorage.DataLakeContents`, `DocumentDB.Contents` (url, database), `AmazonS3.Storage`, `DeltaSharing.Contents`, `Fhir.Contents`, `Hdfs.Files/Contents`, `Salesforce.Data`, `Salesforce.Reports` (the login URL, when given) |
| `account` | `AzureStorage.Blobs`, `AzureStorage.Tables`, `HdInsight.Containers`, `HdInsight.Contents`, `HdInsight.Files` |
| `connection_string` | `Odbc.DataSource/Query`, `OleDb.DataSource/Query` |
| `content` | `Excel.Workbook`, `Csv.Document`, `Json.Document`, `Xml.Tables/Document`, `Parquet.Document`, `Pdf.Tables`, `Lines.FromBinary`, `Access.Database`, `DeltaLake.Table` |

`GoogleBigQuery.Database` is listed with no argument: it names no server (its options record,
`BillingProject` included, is not rewritten).

A `content` function is shown as the `format` of the call it reads, for example `File.Contents`
read by `Excel.Workbook`. The link is found when the call is nested directly in the format
function, or when it goes through one step of the same query.

Each argument has a form:

| Form | Example | Rewritten |
|---|---|---|
| `literal` | `File.Contents("C:\Data\a.xlsx")` | yes |
| `step_literal` | `Path = "C:\Data\a.csv", Source = Csv.Document(File.Contents(Path))` (one binding of that name) | yes, at the step |
| `concat` | `File.Contents("C:\Data\" & Name)` or `File.Contents(RootFolder & "a.xlsx")` | the leading literal only (paths and URLs) |
| `parameter` | `Databricks.Catalogs(Host, HttpPath)` | the parameter's value |
| `query`, `step`, `name` | another query, a computed step, an unknown name | no |
| `call`, `computed` | `File.Contents(Text.Combine({...}))` | no: reported, never guessed |

Each argument also has its byte span in the M text, plus its line and column. A query that does not
tokenize is listed under `unparsed` and left alone.

## Rebasing paths

```json
{"command": "sources.rebase", "params": {"from": "C:\\Data\\Finance", "to": "\\\\files\\share\\fin"}}
```

- A root matches whole folder names: `C:\Data` does not match `C:\Database`. When several roots
  match (in a profile), the longest one wins.
- Windows drive paths and UNC paths compare without regard to case, and `\` and `/` count as the
  same separator. POSIX paths (`/mnt/data`) compare exactly. A drive path never matches a UNC or
  POSIX root.
- The rest of the path takes the new root's separator, so a root can move from Windows to Linux.
  A trailing separator is kept.
- Text parameters whose value is a path under the root are rebased too.
- When the new root is not an absolute path, a warning says so.

**Relative to a parameter.** With `param`, a path under `from` becomes
`RootFolder & "rest\of\path.xlsx"`. The parameter is set to `to` (default `from`) with a trailing
separator. When it does not exist yet, it is added as Desktop writes a parameter:

```
"D:\fin\" meta [IsParameterQuery=true, Type="Text", IsParameterQueryRequired=true]
```

The new parameter gets a lineage tag, Desktop's `PBI_ResultType` annotation and a place at the end
of `PBI_QueryOrder`. A name that needs quoting is written `#"Data Root"`. An existing parameter must
have type Text, and the name must not belong to a table or to another query. When no path is under
`from`, the parameter is not added and a warning says so.

**Servers and the rest.** `servers`, `databases` and `hosts` (`{old: new}`) match exactly without
regard to case, `http_paths` match exactly, and `urls` match by prefix. A text parameter used as a
server, a host and so on is mapped the same way.

**Guarantees.** Only the literals are replaced. Every other byte of the M text stays the same,
including comments, spacing and line ends, and the new text is escaped the way M expects: `"`
doubled, control characters and `#(` written as `#(…)` escapes. The whole rewrite is one edit, so
one `edit.undo` reverts it. `dry_run: true` returns the same result without changing anything.
Each entry of `changes` gives the object, function, role, `before`/`after` values,
`m_before`/`m_after` texts and the span. `parameters` lists parameter values that change, and
`unchanged` lists the location arguments left alone with the reason: `no_mapping`, `parameter`
or `computed`.

## Environment profiles

`bicraft.env.yaml` (or `.yml`, `.json`) sits next to the project ([its parts](../guide/sources-env.md#settings)); `env_file` names another file or gives the profiles inline. A profile may have a
`description`. Unknown keys are errors, so a typo in a deployment file is reported. A mapping may give several old values one new value: one profile then brings a model from any other environment.

**Typed values.** Each value is checked against the parameter's `Type`, or the type of its current
value when it has none:

| Type | Value | M |
|---|---|---|
| Text | a string | `"…"` |
| Number | a number | `2026`, `-2.5` |
| Logical | true/false | `true` |
| Date | `YYYY-MM-DD` | `#date(2026, 1, 1)` |
| DateTime | `YYYY-MM-DDTHH:MM:SS` | `#datetime(…)` |
| Time | `HH:MM:SS` | `#time(…)` |
| Any | a string, a number or true/false | as above |

A parameter with a `List` of allowed values only accepts one of them. The whole profile is refused,
with every problem listed, when it names an unknown profile or a name that is not a parameter (a
case slip gets a "did you mean"), or when a value has the wrong type or is not allowed.

**`env.apply {profile, env_file?, dry_run?}`** sets the parameter values. Values set by the profile
win over mappings. It then rewrites literals as `sources.rebase` does, in one edit. Applying the
same profile again changes nothing.

**`env.check {profile, env_file?}`** is read-only. For each parameter it reports the current value,
the target and one status: `same`, `differs`, `covered` (by a mapping) or `not_covered`, plus how
the sources use it. For each source argument it reports `same`, `differs`, `covered` (through a
parameter the profile covers), `not_covered` or `computed`. `ok` is true when the profile has no
error and covers every literal source and every parameter the sources use. Computed arguments
only add a warning, because no profile can rewrite them.

**`env.list {env_file?}`** is read-only: the file's profiles as `{env_file, count, profiles:
[{name, description, parameters}]}` (`parameters`: how many values the profile sets). The app's
parameters forms run it to offer the profiles in a picker.

**Hostile files.** The file is read by the same bounded YAML reader as `bicraft.tests.yaml`
([ci-tests.md](ci-tests.md)):

- at most 4 MiB, 64 levels and 200,000 values;
- no anchors or aliases, no tags other than the core ones, one document only;
- duplicate keys are errors.

## Exit codes

The commands answer in JSON. 0: done, or the profile covers the model. 1: `check` found gaps or errors, or the edit or the save failed. 2: usage error, unreadable file or profile file, unknown profile,
invalid profile.

## MCP and server mode

The MCP tools are `list_sources`, `rebase_sources`, `apply_env` and `check_env` ([mcp.md](mcp.md)).
`sources.list`, `env.list` and `env.check` are read-only, so readers can run them. `sources.rebase` and
`env.apply` are edits. In server mode, `from`, `to` and the mappings are text in M, not files of
the server, so they are not resolved. `env_file` is a path parameter: it is resolved under the
workspace root, and the default file next to the project must be inside the root too.

## Limits

- A step name bound twice in one query (nested `let`s) is not resolved.
