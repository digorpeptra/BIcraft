# Delta Sharing connector (`crates/deltasharing`)

Status: implemented 2026-12-16 (G21). **It has not been compared with Power BI.** The protocol is
implemented from the sources below, and the connector is tested against the scripted HTTP server of
`crates/deltasharing/src/fake.rs` and against the project's own server, `deltaio/delta-sharing-server` 0.6.7 (2027-01-01,
`crates/deltasharing/tests/real_sharing.rs`, `oracles/real-servers/delta-sharing.sh`): the listings, a table of three Parquet
files with a partition column, a null partition and a column added later, each file read at the address the server signed, and a
row limit. Azurite holds the files there; a provider's Databricks was not tried.

It runs `DeltaSharing.Contents(host, [options])`, the function of Power Query's *Delta Sharing*
connector, in BIcraft's Power Query evaluator. It speaks the open Delta Sharing REST protocol,
reads the Parquet files a table query names with `crates/parquet`, and works over HTTPS unless the
caller turns encryption off. It is opt-in like the other connectors
([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["deltasharing"]` (CLI `--allow-connector deltasharing`).

**Sources.** Microsoft Learn, *Delta Sharing* (Power Query connector page, updated 2026-12-02);
the Delta Sharing protocol description, `PROTOCOL.md` in `delta-io/delta-sharing` (Apache-2.0),
read as a specification, no code taken.

- Learn: the function is `DeltaSharing.Contents(host as text, optional options as nullable
  record)`; the host is the profile file's endpoint; `options[rowLimitHint]` is the *Row Limit*,
  1,000,000 by default; authentication is the profile's bearer token or OIDC; import only. Learn
  documents no Navigator and its M reference page for the function is missing.
- `PROTOCOL.md`: the listings `GET {prefix}/shares`, `/shares/{share}/schemas` and
  `/shares/{share}/schemas/{schema}/tables` (`items[].name`, `nextPageToken`, `pageToken`); the
  table query `POST …/tables/{table}/query` with `limitHint`; its newline-delimited JSON answer (a
  `protocol` line with `minReaderVersion`, a `metaData` line with `schemaString`,
  `partitionColumns` and `format.provider`, then one `file` line per Parquet file with a
  pre-signed `url`, `id`, `partitionValues` and `size`); the Delta-format answer named by the
  `delta-sharing-capabilities` header; change data feed actions (`add`, `cdf`, `remove`); errors
  as `{errorCode, message}`; the profile file (`shareCredentialsVersion`, `endpoint`,
  `bearerToken`, `expirationTime`, and `type` for other sign-ins).

## The function

| Call | Returns |
|---|---|
| `DeltaSharing.Contents(host)` | A navigation table of the server's shares |
| `DeltaSharing.Contents(host, [rowLimitHint = n])` | The same, each table read up to `n` rows |

The host is an `http` or `https` URL with a path prefix (the profile's `endpoint`, such as
`https://sharing.example.com/delta-sharing`); user names, queries, fragments and `.` or `..`
segments are refused, and the scheme and host are compared case-insensitively.
`rowLimitHint` is a whole number from 1 to 2,147,483,647. Every other option, among them
`predicateHints`, `jsonPredicateHints` and the change data feed's `startingVersion`,
`endingVersion`, `startingTimestamp`, `endingTimestamp`, `readChangeFeed` and
`includeHistoricalMetadata`, is refused by name.

## Navigation (BIcraft's own reading)

Learn documents no Navigator. BIcraft gives three levels, each a navigation table with the kinds
`Share`, `Schema` and `Table`; each listing follows `nextPageToken` until it is empty. A token sent
back twice is an error; pages, items per listing and page sizes are bounded. These kinds and the
Navigator's M are BIcraft's own, not compared with Power BI.

## Reading a table

1. `GET …/metadata` gives the schema (columns and partition columns) without reading files.
2. `POST …/query` with `{"limitHint": n}`, where `n` is the smaller of the row limit and the
   query's own limit when no filter is applied. The answer is read line by line: the protocol line
   first (reader version 1 only), then the metadata (Parquet only), then the files. A last line with an `errorMessage`, under
   `endStreamAction` or not, fails the query, as the protocol asks; one with a `nextPageToken` too: its files are not all there.
   A table read up to the call's row limit says at a load and a preview that it may hold more.
3. Each file's pre-signed URL is fetched **without** the bearer token (the signature is in its
   query) and read by `crates/parquet`, file after file, until enough rows have been read.
   A file declaring more bytes than the cap is refused before it is fetched; an error names the
   file's URL without its query.
4. A partition column takes its value from the file's `partitionValues`, read from text by its
   Delta type (an empty or missing value is null); a column the file lacks is null.

Filters are applied locally after reading; sorts, groups and joins are not folded.

## Types

| Delta type | Power Query type |
|---|---|
| `string` | text |
| `long`, `integer`, `short`, `byte` | `Int64.Type`, `Int32.Type`, `Int16.Type`, `Int8.Type` |
| `float`, `double` | `Single.Type`, `Double.Type` |
| `decimal(p,s)` | `Decimal.Type` |
| `boolean` | logical |
| `binary` | binary (refused as a partition column) |
| `date` | date |
| `timestamp`, `timestamp_ntz` | date/time, the UTC clock |

`array`, `map`, `struct`, intervals, variants and any other type are refused with the column's
name and its type. A Parquet value whose type does not fit the schema's is an error naming the
column.

## The token

The bearer token comes from, in order:

- `source.credentials {kind: deltasharing, url, token}` (`authentication` token, bearer or key;
  memory only, by server; `clear: true` forgets it);
- `BICRAFT_DELTA_SHARING_TOKEN`;
- a profile file named by `BICRAFT_DELTA_SHARING_PROFILE`, used only when its `endpoint` is the
  host; an expired profile is refused.

A profile or a credential of another type (OIDC, OAuth) is refused. The token is sent only to the
sharing server, never to the files' URLs, and appears in no error, answer, history or `Debug`
(a server message that quotes it shows `***`). 401 and 403 are credential errors that say how to
set the token.

Other settings: `BICRAFT_DELTA_SHARING_ENCRYPT=0` allows plain HTTP, `_CA_FILE` adds a trusted
root, `_TRUST_SERVER_CERTIFICATE` skips the certificate check. Redirects and proxies are not
followed.

## Privacy and settings

Privacy levels key the server by its URL; the pre-signed file URLs are part of the same source.
Data source settings list the servers used and those with a stored token.
`source.navigate {kind: deltasharing, url, share?}` gives the tables, each with its M.
Get data's *Delta Sharing* entry (2026-12-16) takes the server's URL, an optional share and the
bearer token, which Connect stores through `source.credentials {kind: deltasharing, url, token}`
before `source.navigate`; Data source settings change or clear the token. Tested with
egui_kittest against the fake server (`crates/ui/src/tests/get_data_service_ui_tests.rs`).

## Refused by name

- OIDC and OAuth sign-in;
- the change data feed and its options;
- Delta-format answers (`responseformat=delta`, `deltaProtocol`, `deltaMetadata`) and deletion
  vectors;
- predicate hints and table versions;
- reader versions above 1 and formats other than Parquet;
- asynchronous query answers (`queryStatus`).

## Bounds

Answer lines (16 MiB), files per query (100,000), answer bytes (256 MiB), each file (1 GiB),
listing pages (10,000 of at most 16 MiB), items (100,000), names, URLs, page tokens and columns
(4,096) are capped. The readers are fuzzed (`deltasharing_answers`, [checks.md](../dev/checks.md#fuzzing)).
