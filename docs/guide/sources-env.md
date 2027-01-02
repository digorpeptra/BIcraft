# Move a report from test to production

A report built on your computer reads `C:\Data\sales.xlsx` or a test database. In production it must read something
else. BIcraft changes these addresses in the model's queries, all at once and in one undo step.

## See what a report reads

```sh
bicraft-cli sources Sales.pbip
```

The answer lists each source, with its file, server or address, and where it is written.

## Change an address

In the app: **Change sources**, in the menu of **Home › Transform data**. On the command line, look first with
`--dry-run`, which writes nothing:

```sh
bicraft-cli sources rebase Sales.pbip --from "C:\Data\Finance" --to "D:\Finance" --dry-run
bicraft-cli sources rebase Sales.pbip --server dev-sql=prod-sql
```

To have the folder in one place from now on, make it a parameter of the report:

```sh
bicraft-cli sources rebase Sales.pbip --from "C:\Data\Finance" --param RootFolder
```

## Keep one profile for each place

Write `bicraft.env.yaml` beside the project:

```yaml
version: 1
profiles:
  dev:
    parameters:
      RootFolder: 'C:\Data\Finance\'
  prod:
    parameters:
      RootFolder: '\\files\share\fin\'
    servers:
      dev-sql.example.com: prod-sql.example.com
    databases:
      FinanceDev: Finance
```

Then, in the pipeline that publishes the report:

```sh needs-files
bicraft-cli env check Sales.pbip prod
bicraft-cli env apply Sales.pbip prod
```

`check` changes nothing. It ends with 1 when a parameter of the profile is not in the report, or when a source is covered by no line of the profile, so nothing goes to
production still reading the test database. In the app, the same two are **Analyze › Check environment** and
**Apply environment**.

## Settings

| Part of a profile | Changes | Matches |
|---|---|---|
| `parameters` | the values of the report's parameters | the name |
| `paths` | folders of files | whole folder names; the longest wins |
| `servers`, `databases`, `hosts` | names, whatever their case | the whole name |
| `http_paths` | Databricks warehouses | the whole path |
| `urls` | web addresses | the beginning |

| Option of `sources rebase` | Does |
|---|---|
| `--from`, `--to` | the old and the new folder |
| `--param NAME` | writes the folder once, in a text parameter |
| `--server`, `--host`, `--url` `OLD=NEW` | the same for a server, a Databricks host, an address |
| `--dry-run` | says what would change |

`--env-file FILE` reads the profiles from another file. In YAML, single quotes keep backslashes as they are.

## Limits

- Only an address written in the query is changed. One that a function builds (`Text.Combine`…) is listed as
  computed, and left alone.
- A `.pbix` that holds its data takes new places for its files: their tables are read again there at once, and
  nothing changes if a file is missing.
- A `.pbix` takes another database too. It keeps the rows it has, and says **Data out of date** until you refresh:
  the new database is read then, not before.
- The rows a project keeps stay those of the old source until you refresh.

Which functions are read, and every rule: [sources, for developers](../dev/sources-env.md).
