# Azure Cosmos DB connector (`crates/cosmosdb`)

Status: implemented 2026-12-15 (G21). **It has not been tried against a real Cosmos DB account
or compared with Power BI Desktop.** No account was available, so the REST API is implemented
from the sources below and tested only against the scripted HTTP server of
`crates/cosmosdb/src/fake.rs`.

It runs `DocumentDB.Contents(url [, database, collection, options])`, the function of Power BI
Desktop's Azure Cosmos DB connector (the one Learn's connector list names *Azure Cosmos DB*, apart
from *Azure Cosmos DB v2*), and since 2026-12-15 the v2 connector's `CosmosDB.Contents(host [,
options])` (see *The v2 connector* below), in BIcraft's Power Query evaluator, over the REST API of Cosmos DB's
SQL (Core) API. It reads over HTTPS unless the caller turns encryption off, and signs each request
with the account key. It is opt-in like the other connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["cosmosdb"]` (CLI `--allow-connector
cosmosdb`).

**Sources.** Microsoft Learn: *Visualize Azure Cosmos DB data using Power BI* (the connector takes
the account's endpoint URI from the portal's Keys page, optionally a database and a collection,
asks for the account's credentials the first time, and its Navigator lists the databases, then a
database's collections; a document, and a nested JSON object, is a record; for the NoSQL and
Gremlin APIs only, import mode only); the *Power Query connectors* list (Azure Cosmos DB in Power BI
semantic models only, with no reference page); *Azure Cosmos DB v2* (the v2 connector's
`CosmosDB.Contents(host [, options])`); the REST API pages *Access control in the Azure Cosmos DB
SQL API* (the master-key token and its worked example), *Common Azure Cosmos DB REST request
headers*, *Common Azure Cosmos DB REST response headers*, *List Databases*, *List Collections* and
*Query Documents*, and *HTTP status codes for Azure Cosmos DB* with the *Request rate too large
(429)* troubleshooting page (a throttled request answers 429 with `x-ms-retry-after-ms`, the
milliseconds to wait before retrying it). BIcraft's own black-box record of Desktop 2.159.1231.0's M library
(`crates/mlang/tests/oracle/m_signatures.json`) gives `DocumentDB.Contents` one to four
arguments. Learn no longer publishes a reference page for `DocumentDB.Contents`.

## The function

| Call | Returns |
|---|---|
| `DocumentDB.Contents(url)` | The account's databases: `id` (text), `Collections` (the database's collections, listed when used) |
| a database's `Collections`, or `DocumentDB.Contents(url, database)` | One row per collection: `db_id`, `id` (text), `Documents` (the collection's documents, read when used) |
| a collection's `Documents`, or `DocumentDB.Contents(url, database, collection)` | One row per document: `Document`, a record of every property the service returned, its system properties (`_rid`, `_self`, `_etag`, `_attachments`, `_ts`) included |

The column names (`id`, `Collections`, `db_id`, `Documents`, `Document`) are BIcraft's own: Learn
names none, and they are not compared with Desktop. `id` is the REST API's own name for a
database's and a collection's id.

In a `Document` record, a JSON object is a record (properties in the document's order), an array
a list, a string text, `true`/`false` a logical, `null` null, and a number a whole number when it
is an integer that fits 64 bits, else a floating-point number. Objects and arrays nest at most 64
levels; a deeper document is a source error. The records keep every property, so
`Table.ExpandRecordColumn(Source, "Document", {…})` turns them into columns as the editor's
expand button does.

- `url` is the account's endpoint, `https://<account>.documents.azure.com:443/` (any host and
  port: the local emulator's `https://localhost:8081/` with
  `BICRAFT_COSMOSDB_TRUST_SERVER_CERTIFICATE=1`); no path, query string or user info. `http://`
  is refused unless `BICRAFT_COSMOSDB_ENCRYPT=0` (tests).
- `database` and `collection` are ids: 1 to 255 characters without `/`, `\`, `?` or `#` (the
  characters Cosmos DB refuses in an id). A collection needs its database.
- `options` must be `null`, `[]` or a record whose fields are all null: Learn documents no option,
  so any other field is refused with its name. There is no native query: the M reference
  documents none for this function.

## Requests

Every request sends `x-ms-date` (RFC 1123, UTC), `x-ms-version: 2018-12-31` (the version of
Learn's access-control samples), `Accept: application/json` and `Authorization`, and follows
`x-ms-continuation` until the service sends none:

| Table | Request | Resource type, link signed | Array read |
|---|---|---|---|
| databases | `GET /dbs` | `dbs`, empty | `Databases` |
| collections | `GET /dbs/<db>/colls` | `colls`, `dbs/<db>` | `DocumentCollections` |
| documents | `POST /dbs/<db>/colls/<coll>/docs`, body `{"query":"SELECT * FROM root","parameters":[]}` | `docs`, `dbs/<db>/colls/<coll>` | `Documents` |

The query also sends `Content-Type: application/query+json` (no charset),
`x-ms-documentdb-isquery: True`, `x-ms-documentdb-query-enablecrosspartition: True` (a
partitioned collection is read across its partitions; a single-partition one ignores it) and
`x-ms-max-item-count: -1` (Learn's recommended value: the service picks the page size). Path
segments are percent-encoded; the signed link holds the ids as written.

**The master-key token.** The string to sign is the verb and the resource type in lower case,
the resource link (the parent's link for a listing or a query), and the `x-ms-date` value in lower
case, each followed by a line feed, then one more line feed. Its HMAC-SHA256 under the
base64-decoded account key, in base64, is the signature; the header is
`type=master&ver=1.0&sig=<signature>` URL-encoded. `sign::tests::worked_example_of_learn` checks
the token against Learn's worked example (its key, date and `dbs/ToDoList` give the token the page
shows). Resource tokens and Microsoft Entra tokens are not supported.

## Errors and bounds

- HTTP 401 and 403: a credential error, asking for the account key in Data source settings.
  400, 404, 409 and 412: a catchable `DataSource.Error` (a missing database or collection, a
  refused query). 429 (request units used up): the request is sent again (re-signed) after the
  `x-ms-retry-after-ms` the answer names, else after a backoff of 1 s doubled each time, at most
  5 times, at most 10 s a wait and 30 s in all (`Settings::retry`, the policy shared with Google
  Analytics and Azure Resource Graph, `bicraft_data::retry`); past those bounds, and for other
  statuses, a network error, which for a 429 says how often it was retried and the wait the
  service asked for. An error body's `code` and `message`, when it is a JSON object with them, are quoted
  (at most 300 characters each).
- Every request has one deadline from the connection to the last byte (10 minutes; connection
  15 s); a page is at most 32 MiB, a listing or query at most 100 000 pages and the evaluator's row
  cap; a continuation sent back twice in a row is an error. No proxy, no redirect.
- The key is never logged, returned or shown in an error (`AccountKey`'s `Debug` hides it).

## Engine

- `source.credentials {kind: cosmosdb, url, key}` keeps the key in memory for the session, keyed
  by the endpoint's host (`:port` when not 443); `clear: true` forgets it. Without one, the
  connector reads `BICRAFT_COSMOSDB_KEY`. There is no organizational sign-in for this connector.
- Privacy levels (`source.privacy {kind: cosmosdb, source: url}`) and Data source settings key the
  account by the same host, whatever the URL's case, port 443 or trailing `/`.
- `source.navigate {kind: cosmosdb, url, database?}` lists the collections of each database
  (`database.collection`, kind `Table`), each item's `m` one step,
  `DocumentDB.Contents(url, database, collection)`; preview and load with
  `allow_connectors: ["cosmosdb"]`. The Navigator's M is BIcraft's own (Learn shows none), not
  compared with Desktop.
- The app's Get data window has an *Azure Cosmos DB* entry (2026-12-15): the account's URL, an
  optional database and the account key, stored with `source.credentials` before
  `source.navigate` runs. Data source settings list the account by its host, take a new key
  (never shown back) and clear it.

## The v2 connector

`CosmosDB.Contents(host [, options])`, the *Azure Cosmos DB v2* connector, runs since 2026-12-15
over the same client (`crates/cosmosdb/src/v2.rs`, connector `cosmosdb`, the same account key and
requests as above). Learn's *Azure Cosmos DB v2* page (updated 2026-10-22, read on 2026-12-15;
its M reference page `cosmosdb-contents` answered 404) gives: data source kind `CosmosDB`,
authentication Key or Microsoft Entra ID, one required parameter `host` (sample
`https://contoso.documents.azure.com:443/`), an optional options record, a Navigator of
"databases and tables", a schema inferred from a sample of the first 1,000 documents (a property
added later may be missing), no support for arrays, objects, hierarchical structures or
non-string values in object properties, and three options, all text.

| Point | What BIcraft does |
|---|---|
| `host` | the account's endpoint, read as `DocumentDB.Contents`' `url` (same checks, same credential and privacy key) |
| Navigation | the databases (`Name`, `Kind` `Database`), then a database's containers (`Name`, `Kind` `Table`), navigated by `Name` and `Kind`; the key columns are BIcraft's own (Learn names none), not compared with Desktop |
| Columns | the top-level properties of the container's first 1000 documents (the first pages of `SELECT * FROM root`, the pages after them unread) whose values there are text, numbers, logicals or null, in the order they first appear; a property holding an object or array in the sample is left out (Learn: complex types not supported); types: logicals `Logical`, whole numbers that fit 64 bits `Int64.Type`, other numbers `number`, text `text`, a mix of whole and fractional numbers `number`, any other mix or only nulls `any` |
| Rows | every document of the container, each property in its column, a missing property null; a property not in the sample is dropped; a value of another type than its column (text in a number column, an object) is a catchable `DataSource.Error` naming the property, never a silent null |
| Folding | none sent to the service: no column is marked comparable, so the evaluator keeps filters, sorts and aggregates; column selections, null tests and row limits apply to the rows read, and a row limit without a filter reads only the pages it needs |
| `NUMBER_OF_RETRIES` | a whole number from 0 to 100, as text or a number (Learn's default 5): the retries of an answer HTTP 408, 412 or 429, which this connector retries (Learn); the waits stay bounded as above (10 s each, 30 s in all), so a large count can stop at the total wait first |
| `ENABLE_AVERAGE_FUNCTION_PASSDOWN` | `0` or `1` (Learn's default 1), accepted: BIcraft never sends an average to the service and computes it itself, Learn's behaviour for `0` |
| `ENABLE_SORT_PASSDOWN_FOR_MULTIPLE_COLUMNS` | `0` or `1` (Learn's default 0), accepted: BIcraft sorts every sort itself, Learn's behaviour for `0` |
| other options | refused by name; a null field is ignored |

`source.navigate {kind: cosmosdb_v2, url}` lists each database's containers
(`database.container`, kind `Table`), each item's `m` BIcraft's own (Learn shows none):

```m
let
    Source = CosmosDB.Contents("https://contoso.documents.azure.com:443/"),
    Sales_Database = Source{[Name="Sales",Kind="Database"]}[Data],
    Orders_Table = Sales_Database{[Name="Orders",Kind="Table"]}[Data]
in
    Orders_Table
```

Preview and load with `allow_connectors: ["cosmosdb"]`. Data source settings list the account
with both functions. Get data has no *Azure Cosmos DB v2* entry yet.

## Not done

A real account; a comparison with Desktop (column names, the Navigator's M, number and date
types, the v2 connector's inferred columns and navigation keys); resource tokens and Microsoft
Entra sign-in (the v2 connector's second authentication kind); the Gremlin API; folding (v1), and
the v2 connector's passdown of filters, sorts and aggregates (DirectQuery); the v2 connector's
Get data entry.
