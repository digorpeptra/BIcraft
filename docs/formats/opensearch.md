# OpenSearch connectors (`crates/opensearch`)

Status: implemented 2026-12-16 (G21). It has not been compared with Power BI, nor tried on an Amazon OpenSearch Service
domain. The SQL plugin's REST API is implemented from the sources below, and the connector is tested against
the scripted HTTP server of `crates/opensearch/src/fake.rs`, which checks each request's sign-in
(it recomputes every AWS signature on its own), and against a real OpenSearch 2.19.9 in a container (2027-01-01, `crates/opensearch/tests/real_server.rs`,
`oracles/real-servers/opensearch.sh`): TLS and a password, an index of every type read over cursor pages, and 22 steps (filters, lists, sorts,
a grouping) whose answers are those of the rows read whole.

It runs `OpenSearchProject.Contents(Server, Port, UseSSL)` and
`AmazonOpenSearchService.Contents(Server, Port, UseSSL)`, the functions of Power Query's
*OpenSearch Project* and *Amazon OpenSearch Service* connectors, in BIcraft's Power Query
evaluator. Both run through one connector, `opensearch`, and are opt-in like the others
([data-sources.md](data-sources.md), *Connectors*): they run only for
`allow_connectors: ["opensearch"]` (CLI `--allow-connector opensearch`).

The same crate also runs `ElasticSearch.Database`, over Elasticsearch's SQL API, as the connector
`elasticsearch`: see [Elasticsearch](#elasticsearch) at the end of this note.

**Sources.**

- Microsoft Learn, *OpenSearch Project* and *Amazon OpenSearch Service* (Power Query connector
  pages, updated 2026-12-02): data source kinds `OpenSearchProject` and
  `AmazonOpenSearchService`; three required parameters, `Server` (text), `Port` (number) and
  `UseSSL` (logical); authentication `AWS_SIGV4`, `BASIC` and `NONE` for both; Import and
  DirectQuery.
- The connector's M source, Apache-2.0, in github.com/opensearch-project/sql-odbc,
  `bi-connectors/PowerBIConnector/src/OpenSearchProject.pq` (branch `main`, last change to the
  folder at commit `83786a7922caead6c5803ea35c1cc40413f130dc`). It was read for facts only; no
  code was copied or ported. Facts taken from it:
  - two later optional parameters, `HostnameVerification` (logical) and `FetchSize` (number;
    `-1` lets the server decide, `0` turns paging off);
  - the host is `Uri.Parts(Server)[Host]` and the scheme follows `UseSSL`;
  - the authentication kinds map to `Auth = NONE`, `BASIC` (user name and password) and
    `AWS_SIGV4`, whose only field is the region (the `Key` labelled *Region*);
  - the navigation table comes from `Odbc.DataSource` with `HierarchicalNavigation = false`: one
    flat list of tables.
  
  No Amazon-specific M file is in that folder.
- OpenSearch documentation, *SQL and PPL API* (`POST /_plugins/_sql`, `format=jdbc`, `fetch_size`,
  `cursor`, `POST /_plugins/_sql/close`), *Response formats* (the JDBC answer), *Metadata queries*
  (`SHOW TABLES LIKE`, `DESCRIBE TABLES LIKE`) and *Data types*.
- AWS, *Signature Version 4 for API requests* (signatures by `crates/sigv4`, shared with
  [amazon-s3.md](amazon-s3.md)); OpenSearch Service's signing name is `es`.

## The functions

`(Server, Port, UseSSL [, HostnameVerification [, FetchSize]])`:

- `Server` is a host, or a URL whose host is kept. A port written in it is dropped, because the
  port is the second argument.
- `Port` is a whole number from 1 to 65535.
- `UseSSL` is `true` (HTTPS) or `false` (HTTP).
- `HostnameVerification = false` accepts any server certificate. That is wider than the driver's
  option, which only skips the name check. The default is `true`.
- `FetchSize` is the number of rows per page:
  - `null`, `-1` or `0` gives BIcraft's default of 1,000, the plugin's documented default. An unpaged reply, which `0` asks
    for, holds the first 10,000 rows at most (`plugins.query.size_limit`) and does not say that it was cut;
  - any other value from 1 to 10,000 is used as given.

Anything else is refused by name.

## Requests

Each statement is a `POST /_plugins/_sql?format=jdbc` whose JSON body carries `query` and, to page,
`fetch_size`. The first answer gives these keys:

- `schema`: a list of `{name, type}`;
- `datarows`;
- `total`, `size` and `status`;
- `cursor`, while more rows remain.

Each later page is the same `POST` with `{"cursor": …}` alone. It answers `datarows` and the next
`cursor`, and the last page has none. A read stopped early (a row limit reached, the caller's row
cap, an error) closes its cursor with `POST /_plugins/_sql/close {"cursor": …}`. The close's answer
is not read.

An error answer is `{"error": {"reason", "details", "type"}, "status"}`, or AWS's
`{"message": …}`. It is mapped by status:

- 401 and 403 are a credentials error;
- 400 and 404 are a catchable `DataSource.Error`, for example an index that does not exist;
- anything else is a network error.

Every exchange is bounded:

- one deadline for the whole statement, 10 minutes;
- 64 MiB per page;
- 100,000 pages per statement;
- 1,000,000 rows per page;
- 10,000 columns;
- cursors of 64 KiB;
- 100,000 indexes listed.

There is no proxy and no redirect. These bounds are checked by `tests/fuzz_smoke.rs` and the fake
cluster's endless-cursor test.

## Sign-in

The credential comes from `source.credentials {kind: opensearch, server, authentication}`, kept
in memory by host whatever the port. Without one, the connector reads the
`BICRAFT_OPENSEARCH_*` variables, and with none of those it signs in anonymously. The three
authentication kinds are Learn's, available to both functions:

- `anonymous` (`NONE`): no `Authorization` header.
- `basic` (`BASIC`): `Authorization: Basic` with the user name and password.
- `aws_sigv4` (`AWS_SIGV4`): AWS Signature Version 4 for service `es`. It signs the `host`,
  `x-amz-content-sha256` (the body's SHA-256), `x-amz-date` and, for temporary credentials,
  `x-amz-security-token` headers. The region is the one given with the key. Without one, it is
  the region a `*.<region>.es.amazonaws.com` host names, and on any other host its absence is an
  error. The access key is entered with the region. The connector's own `AWS_SIGV4` mode reads
  the region from the credential and the key from the AWS SDK's default chain, which BIcraft does
  not read.

A password or key goes over HTTPS only, unless the settings allow plain HTTP; only the tests
against the plain-HTTP fake do. The password, secret access key and session token are masked out
of every message.

## Navigation, columns and types

- **Navigation.** `SHOW TABLES LIKE %` gives one flat list of the cluster's indexes, as
  `TABLE_NAME`, each with `Kind = "Table"`. BIcraft's Navigator writes
  `Source{[Name="<index>",Kind="Table"]}[Data]`. Desktop's step was not compared: the connector's
  own test file navigates by `{[Item=…, Schema=null, Catalog=null]}`, which BIcraft does not read
  yet.
- **Columns.** An index's columns come from `DESCRIBE TABLES LIKE '<index>'`, using
  `COLUMN_NAME` and `TYPE_NAME`. The `LIKE` pattern's `_` and `%` can match other indexes, so the
  answer is filtered on the exact `TABLE_NAME`. An `object` field with listed sub-fields is
  read through those sub-fields, under their dotted names (`address.city`).
- **Types.** The JDBC type names, case ignored, map to M types:

  | JDBC type | M type |
  |---|---|
  | `text`, `keyword`, `string`, `ip` | text |
  | `long` | Int64 |
  | `integer` | Int32 |
  | `short` | Int16 |
  | `byte` | Int8 |
  | `double`, `scaled_float` | Double |
  | `float`, `half_float` | Single |
  | `boolean` | logical |
  | `date`, `timestamp`, `datetime`, `date_nanos` | datetime |
  | `time` | time |

  An index's `date` field is a `TIMESTAMP` in the SQL plugin (*Data types*), so it is a date and
  time here, and a value written as a date alone reads as midnight.
- **Other types.** Any other type (`nested`, a nested field's sub-fields, `geo_point`, `binary`,
  `object` without sub-fields, …) is listed as `any`. Reading it is refused with the field's and
  the type's names, so the column can be removed before loading. Multi-valued text cells keep
  their JSON text.

## Folding

The rows are a `SELECT` of the columns read, with names delimited by backticks; a name holding a
backtick or a control character is refused. Columns are marked not comparable, so only null tests
(`IS NULL`, `IS NOT NULL`, under `AND` and `OR`) fold into `WHERE`. Every other filter, sort or
grouping runs in the evaluator. A row limit is applied while reading: the page size is at most the
limit, and the cursor is closed once the limit is reached.

## In the app

Get data has an *OpenSearch Project* and an *Amazon OpenSearch Service* entry (2026-12-16): the
server, an optional port, whether the connection is encrypted (SSL, on by default), then nothing
stored (the credential held, else the environment's, else anonymous), a user name and password,
or an AWS access key with an optional session token and region; Connect runs
`source.credentials {kind: opensearch}` with what is typed, then `source.navigate`. Data source
settings show the credential's kind and change it (anonymous, Basic or an AWS key). Tested with
egui_kittest against the fake cluster (`crates/ui/src/tests/get_data_service_ui_tests.rs`).

## Not done

- The `{[Item, Schema, Catalog]}` navigation keys.
- Comparison filters, sorts and limits written in the SQL.
- PPL.
- Amazon OpenSearch Serverless (service `aoss`).
- The AWS SDK's credential chain (profiles, instance roles).

## Elasticsearch

Status: implemented 2026-12-16 (G21); document identifiers, URL path prefixes and the array
decision added the same day. **It has not been compared with Power BI.** It is tested against the
same scripted server in its Elasticsearch mode (`fake::Script::elasticsearch`), which also serves the search API, and against a
real Elasticsearch 8.17.0 in a container (2027-01-01, `crates/opensearch/tests/real_elasticsearch.rs`,
`oracles/real-servers/elasticsearch.sh`): TLS and a password, an index of eleven columns over cursor pages, the same rows with
their identifiers through the search API, and 22 steps whose answers are those of the rows read whole.

Sources: Microsoft Learn, *Elasticsearch* (Power Query connector page, updated 2026-10-12:
function `ElasticSearch.Database`, a required `url` and an optional nullable `keyColumnName`,
*Column name for document identifiers*, the name given to the column that holds the document
identifiers, which are omitted when the field is empty or left out; authentication Anonymous and
Basic; Preview; the page says nothing about arrays, nested fields, types or URL paths);
Elastic's public documentation of Elasticsearch SQL: *SQL REST API* (with its
`field_multi_value_leniency` parameter), *Response data formats*, *Paginating through a large
response*, *SQL limitations*, *SHOW TABLES*, *SHOW COLUMNS*; and of the REST API: *Search*,
*Paginate search results*, *Open point in time*, *Close point in time*. No Elastic source code was
read.

It runs through this crate's client, answers, statements and source in the `Elasticsearch`
dialect (`Dialect::Elasticsearch`, `crates/opensearch/src/elastic.rs`): the exchange is the same
shape as OpenSearch's SQL plugin, so it is a dialect of that crate rather than a crate of its own.
It runs only for `allow_connectors: ["elasticsearch"]`.

- **The function.** `ElasticSearch.Database(url [, keyColumnName])`. `url` is `https://` or
  `http://`, a host, an optional port (the scheme's by default) and an optional path, with no
  query, fragment or user information. A `keyColumnName` that is null or empty (blank) gives no
  identifiers, as Learn says. A non-empty one (at most 1,024 characters, no control character)
  names the column of the document identifiers (below).
- **A URL with a path.** The path is a prefix every request goes under, for a cluster behind a
  proxy (`https://host/es` sends `POST /es/_sql?format=json`, `POST /es/<index>/_pit`, `DELETE
  /es/_pit`). A trailing `/` is dropped. Its segments hold only letters, digits, `-`, `.`, `_`
  and `~`; an empty, `.` or `..` segment and percent-encoding are refused, so no request can go
  above the prefix. An index name in a request path is percent-encoded as one segment. Credentials
  are still kept by host, so two clusters under one host share them.
- **Requests.** `POST /_sql?format=json` with `{"query", "fetch_size"}` (1,000 by default; the
  size is always sent), then `{"cursor"}` for each later page until a page has none. The first
  page answers `columns` (`{name, type}`) and `rows`; later pages answer `rows` and the next
  `cursor`. A read stopped early closes its cursor with `POST /_sql/close {"cursor"}`. Errors are
  `{"error": {"root_cause", "type", "reason"}, "status"}`, mapped by status as for OpenSearch.
  The bounds are OpenSearch's.
- **Navigation.** `SHOW TABLES` gives the indexes and aliases (its `name` column) as one flat
  list, each `Kind = "Table"`, written `ElasticSearch.Database(url){[Name="<index>",Kind="Table"]}[Data]`.
  This is BIcraft's own shape: Learn shows no Navigator for this connector and none was compared
  with Desktop.
- **Columns and types.** `SHOW COLUMNS FROM "<index>"`, its `column` and `mapping` (the
  Elasticsearch type, the one the `SELECT`'s answer gives). The types map as in the table above:
  `keyword`, `text`, `ip` to text, `long`, `integer`, `short`, `byte`, `double`, `float`,
  `half_float`, `scaled_float`, `boolean`, `datetime` and `date`. Datetimes are read in the JSON
  format's ISO 8601 (`2026-01-02T03:04:05.678Z`). An `object` field is read through its
  sub-fields under their dotted names, as `SHOW COLUMNS` lists them. A `nested` field and its
  sub-fields, `unsigned_long`, `version`, `geo_point` and any other type are listed as `any` and
  refused by field and type name when read.
- **Document identifiers (`keyColumnName`).** The SQL API gives no document `_id`, so with a key
  column BIcraft reads an index's rows through the search API instead. The navigation, the
  columns from `SHOW COLUMNS` and their types stay the SQL path's; the key column (text) comes
  first, then the same fields (BIcraft's order: Learn shows none). A key column named like a field
  of the index is refused by name. The read:
  - `POST /<index>/_pit?keep_alive=1m` opens a point in time (Elasticsearch 7.10 or later);
  - each page is `POST /_search` (no index in the path, as Elastic requires with a point in time)
    with `size` (the SQL path's fetch size, 1,000 by default, or the row limit when smaller),
    `pit {id, keep_alive: 1m}`, `sort [{_shard_doc: asc}]`, `track_total_hits: false`, `_source:
    false` and `fields` (the fields read; dates with `format: strict_date_optional_time`, the SQL
    API's JSON format); from the second page, `search_after` holds the last hit's `sort` values;
  - each answer's `pit_id` is the identifier the next page uses (Elastic: always the latest);
  - a page with fewer hits than `size` is the last;
  - `DELETE /_pit {id}` closes the point in time however the read ends: read to the end, stopped
    by the row limit, the row cap or an error.

  Each hit gives `_id` (the key column) and `fields`. Elastic's *SQL limitations* says the SQL API
  reads its columns through the same `fields` option, so the values are the SQL path's: an object's
  dotted leaves, numbers, booleans, ISO 8601 dates. `fields` answers a list per field: none is
  null and one is the value. A search that timed out or where a shard failed is an error, never a
  partial table. The page, byte, time and row bounds are the SQL path's.
- **Arrays.** Elastic's *SQL limitations*: the mapping does not say whether a field holds several
  values, and the SQL API throws an exception when it meets one, unless the REST parameter
  `field_multi_value_leniency` is true (false by default; Elastic's drivers turn it on), which
  returns the array's first value "with no guarantee of consistent results". Learn says nothing
  about arrays, so BIcraft keeps the refusal. Through the SQL API it sends no leniency, and the
  cluster's exception comes back as a `DataSource.Error` in Elasticsearch's own words (whether it
  names the field is Elasticsearch's text, which Elastic does not document). Through the search
  API, BIcraft refuses a field with several values by its name and the document's identifier.
- **Folding.** Names are double-quoted (a name holding `"` is refused); only null tests and the
  row count fold, as for OpenSearch. With a key column, no filter folds: the evaluator filters the
  rows after the read; a row limit with no filter before it still stops the read. *View native
  query* shows nothing then (the pages name a point in time opened when read).
- **Sign-in.** `source.credentials {kind: elasticsearch, url, authentication: anonymous | basic,
  user, password}`, kept in memory by the URL's host, apart from OpenSearch's; else
  `BICRAFT_ELASTICSEARCH_USER` / `_PASSWORD`; else anonymous. A password goes over HTTPS only. An
  AWS key is refused. `BICRAFT_ELASTICSEARCH_CA_FILE` and `_TRUST_SERVER_CERTIFICATE` set the TLS
  trust.
- **Engine.** `source.navigate {kind: elasticsearch, url, key_column?}`; privacy levels under the kind
  `elasticsearch`, keyed by the URL (as a web URL); Data source settings list the source and edit
  or clear its credential (anonymous or Basic).

Get data has an *Elasticsearch* entry (2026-12-16), after the OpenSearch ones: the cluster's URL,
then nothing stored (the credential held, else the environment's, else anonymous) or a user name
and password (no AWS key: Learn lists anonymous and Basic); Connect runs `source.credentials
{kind: elasticsearch, url, authentication: basic}` when a user is typed, then `source.navigate
{kind: elasticsearch, url}`. Since 2026-12-17 it has an optional *Key column name* field after
the URL: `source.navigate {kind: elasticsearch, url, key_column}` (blank: none; over 1,024
characters or with a control character: refused) writes `ElasticSearch.Database(url,
"<name>")` into each item, whose rows then come through the search API with the identifiers
first (above). Tested with egui_kittest against the fake cluster's
Elasticsearch mode (`crates/ui/src/tests/get_data_service_ui_tests.rs`).

Not done for Elasticsearch:

- API keys and other sign-ins Learn does not list.
- Arrays: refused (above), since neither Learn nor Elastic says what Power Query shows for them.
- Filters folded into the search's `query` with a key column (they apply after the read).
