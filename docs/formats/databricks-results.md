# Results of the Databricks SQL Statement Execution API (`crates/databricks`)

Status (G856, 2026-12-26): results come as Arrow files, several at a time, when external links are allowed, and
as JSON otherwise. Tried on a real workspace on 2026-12-31 by the maintainer (*Tested*). The rest of the
connector is in [data-sources.md](data-sources.md#databricks).

**Sources.** Microsoft Learn, *Statement Execution API: Run SQL on warehouses* (Azure Databricks,
learn.microsoft.com/azure/databricks/dev-tools/sql-execution-tutorial, updated 2026-12-10); the API reference
*Statement Execution*, read in the documentation of Databricks' SDK for Python 0.180.0 (Apache-2.0,
`databricks/sdk/service/sql.py`), docs.databricks.com not being reachable from where this was written; the Arrow format
([arrow.md](arrow.md)).

## What the documentation says

| | `INLINE` | `EXTERNAL_LINKS` |
|---|---|---|
| Formats | `JSON_ARRAY` only | `JSON_ARRAY`, `ARROW_STREAM`, `CSV` |
| Largest result | 25 MiB, by Databricks' own count of bytes; past it the statement fails | 100 GiB; past it the result is cut and `truncated` is true |
| Where the rows are | in the workspace's answers | in files of the workspace's cloud storage, one a chunk, each named by a link |

- **Chunks.** The manifest gives `total_chunk_count`, `total_row_count` and, for each chunk, its index, rows, first row and bytes. `GET …/result/chunks/{n}` may be
  called in any order and in parallel. An answer has one link today; its list leaves room for more.
- **Links** hold 15 minutes at most. Each one has its `expiration`; what a storage answers after it depends on the cloud. Asking for the chunk again gives a new
  link. The result itself is kept one hour after the statement succeeded, whatever is asked meanwhile.
- **A link is a credential**, and so are the values of its `http_headers`: neither is to be logged, and the workspace's token must not be sent with them.
- **What may be forbidden.** Databricks can turn `EXTERNAL_LINKS` off for a workspace, on a support request. A firewall on the workspace's storage refuses
  the networks it does not list. The documentation gives neither the error of the first nor the status of the second.
- **The format belongs to the statement**: to have the rows another way, the statement runs again.

Not said there: how each SQL type is held in Arrow, the text of nested values in `JSON_ARRAY`, and whether files may be compressed when nobody asked.

## What BIcraft asks for

With external links, requests go to another host than the workspace. Who chooses, the first that says (since 2026-12-31, G1308): the command
(`external_links`), the workspace's own setting for the session (`source.credentials {kind: databricks, server, external_links}`; the switch *Large results
through the workspace's cloud storage* of Get data and Data source settings), `BICRAFT_DATABRICKS_EXTERNAL_LINKS`; else yes on the user's computer and no in server
mode, where users give no credential nor choice: the administrator turns it on by the variable.

Without them everything is `INLINE` JSON, and a result past the limit fails: the message says that it is too large and what to allow, not Databricks' words about a
`disposition`. In the app, a refresh or a load asks, and starts again once allowed.

**Reading such a result in pieces, without links, is not done.** Several statements with `LIMIT` and `OFFSET` give the rows of one table only when their order is
total and nothing writes in between. A view or a query promises neither, so rows could be missing or come twice without a sign.

With them:

| The rows | Asked for |
|---|---|
| Listings, a table's columns | inline |
| A query limited to 1,000 rows or fewer, a total without groups | inline; as below when that statement fails or is cut |
| Any other query | Arrow files |

The size of a result is not known before its statement ran, so the limit written in the query is what tells a small one. Then, before any row was handed over:

| What happens | Next |
|---|---|
| The workspace refuses the format or the links (HTTP 400, 403, 422 or 501, or a failure that names them) | Arrow files → JSON files → inline; remembered until the end of the refresh |
| The storage refuses the links, or cannot be reached | inline; tried again for the next statement, since the storage may only be away for now |
| A column is nested (`ARRAY`, `MAP`, `STRUCT`), an `INTERVAL`, a `VARIANT` or of an unknown type; a file is compressed | JSON files: the text is then the API's own |

Each step runs the statement once more. When the last one fails too, the error gives its reason and those of the ways before.
A SQL error is told at once. After the first rows, a failure is an error: rows never come twice.

## Reading the files

- **Requests** to a storage have the headers the link asks for, never `Authorization` or one that holds the token. They follow no redirect, are HTTPS, and go through
  the client every connector uses: a server's rule on addresses ([server-mode.md](../dev/server-mode.md)), the proxy and the company's authorities hold. A message names the storage's host, never
  the rest of the link.
- **A refused link** (HTTP 4xx) is asked again, twice at most for a file; HTTP 408, 429 and 5xx, and a broken connection, are tried again
  as the API's own requests are.
- **Four files at a time**, handed over in the order of the rows. At most eight are held, and 128 MiB of them by the manifest's sizes (one
  larger file goes alone); a file is at most 512 MiB. An Arrow file is decoded into columns on the thread that fetched it, no row being made; a JSON one is read there too, and its rows are handed over when its turn comes.
- **No row may be missing**: each file must have the rows its chunk announces, and all together the total.
- The files must be read within an hour of the statement's success, the time Databricks keeps them.

| Databricks | Arrow type taken | Value |
|---|---|---|
| `STRING`, `CHAR`, `VARCHAR` | Utf8 | as is |
| `BOOLEAN` | Bool | |
| `TINYINT` … `BIGINT` | Int | exact |
| `FLOAT` | 32-bit float | the double its shortest text reads as: 0.1, not 0.10000000149011612 |
| `DOUBLE` | 64-bit float | exact |
| `DECIMAL(p,s)` | Decimal, 32 to 128 bits | every digit, `s` decimal places |
| `DATE` | Date | years 0 to 9999, else an error, as for a JSON text |
| `TIMESTAMP`, `TIMESTAMP_NTZ` | Timestamp, any unit | cut to 100 ns; UTC when it has a zone |
| `BINARY` | Binary | |
| `VOID` | Null | blank |

A column that comes as text in Arrow is read as the JSON answer's text would be, and one of any other pair makes the rows be asked for as JSON.

**Tested.** On a real workspace (a SQL warehouse, invented rows, read only; BIcraft 0.16.1, 2026-12-31, by the maintainer): sign-in by token; catalogs, schemas and tables; 4,520 rows and
four questions, the same imported and live; 1 M rows of 8 columns in 9 s (258 MB of memory at the peak), 10 M rows in 117 s (1.3 GB, a busy machine), both with external links; count, sums, distinct texts,
blanks, booleans and last date and time equal to the figures worked out apart. Types: `TINYINT`, `BIGINT` past 2^53, `FLOAT`, `NaN`, the infinities, `DECIMAL(38,9)` (as a double), a date of 1899, `TIMESTAMP_NTZ`,
a time zone (stored in UTC), an array, a map, a struct, a `VARIANT`, an interval (as text), an emoji, a null; a `BINARY` column is left out of a load, as for the other sources. Not tried there: a cancel, folding by
random questions, a Microsoft Entra sign-in, and the default and the question described above.

On the fake: tables drawn at random with a column of every type load alike as Arrow files and as JSON answers, straight into columns and as
values; files written by pyarrow 27.0.0 give the values of the same rows in JSON (`crates/databricks/testdata/SOURCE.txt`).
`BICRAFT_DATABRICKS_LIVE_DIR` names a folder with `host`, `http_path`, `catalog` and `token` for one run against a real workspace: rows made with
`range(…)`, as Arrow and as JSON, nothing written.
