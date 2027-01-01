# ClickHouse connector (ClickHouse's HTTP interface, `crates/clickhouse`)

Status: implemented 2026-12-13 (G21) from the sources below, and tested against the scripted HTTP server of
`crates/clickhouse/src/fake.rs`; run against a real ClickHouse 26.12.5.12 (the public container image, plain
HTTP) since 2026-12-23 (G482, *Tested*), and 26.12.13.5 since 2027-01-01. ClickHouse Cloud was not reached. Each statement has a `query_id` of its own, by which one
nobody waits for is stopped (`KILL QUERY`): the server goes on with a statement whose client has gone.
`ClickHouse.Database(server, port [, database [, options]])` in BIcraft's Power Query evaluator,
over ClickHouse's HTTP interface, HTTPS unless the caller turns encryption off, signing in with a
user name and password. Opt-in like the other database connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["clickhouse"]` (CLI `--allow-connector
clickhouse`).

**Sources.** Microsoft Learn's page `power-query/connectors/clickhouse` (updated 2026-10-09: the
function with a server, a port, an optional database and optional options; options written as
`Key=Value` text with `Timeout`, `SSLMode` and `UseUnicode`; Basic authentication; Import and
DirectQuery; the Navigator by database then table; ports 8123, 8443 and 443 in its examples, no
default stated; 64-bit unsigned integers not loaded as numbers). ClickHouse's public documentation
(clickhouse.com/docs, read on 2026-12-13): its Power BI integration page, `interfaces/http` (ports 8123
and 8443, `POST` of the statement, the `X-ClickHouse-User` and `X-ClickHouse-Key` headers, the `database` and
`default_format` URL parameters, settings as URL parameters, errors as `Code: N. DB::Exception: …`,
also at the end of an answer whose status was already sent), `interfaces/formats/
JSONCompactEachRowWithNamesAndTypes`, `sql-reference/data-types/decimal` (no arithmetic between
`Decimal` and floats; with an integer, the decimal's type and scale; overflow an error),
`sql-reference/syntax` (a numeric literal with a point is a `Float64`; keywords are
case-insensitive only where they are SQL-standard or follow MySQL or PostgreSQL: "all other
keywords (including functions names) are case-sensitive"), the pages of `count`, `sum`, `min`,
`max`, `avg` (`aggregate-functions/reference`), `coalesce` and `nullIf`
(`functions/functions-for-nulls`), `sign` (`functions/math-functions`), `floor`
(`functions/rounding-functions`) and `abs` (`functions/arithmetic-functions`), none listing
another spelling,
`sql-reference/functions/type-conversion-functions` (`toDecimal128` of a string, `toInt64`
truncating and wrapping), `sql-reference/functions/rounding-functions`, and its data types and
`system.databases` and `system.tables` tables. No code was read or copied; no GPL source was
read.

## The function

`ClickHouse.Database(server, port [, database [, options]])` (two to four arguments, as the M
signatures list). `server` is a host name or address, an `http://` or `https://` prefix and a
trailing `/` dropped; `port` a whole number from 1 to 65535 or `null` (8443, the HTTPS port, by
default; a `host:port` server text gives the port too). `database` is optional: given, the Navigator
shows that database alone and each statement runs in it. `options` is Learn's text (`"Timeout=600;
SSLMode=require"`) or a record with the same fields:

| Option | Effect |
|---|---|
| `Timeout`, `CommandTimeout` | seconds (1 to 86 400) or a duration: the deadline of one statement, its whole answer included (600 s by default) |
| `ConnectionTimeout` | seconds or a duration: the TCP and TLS connection deadline (15 s by default) |
| `SSLMode` | `require` forces HTTPS, `disable` or `none` turns it off, `allow`, `prefer` or empty leave the connector's setting |
| `UseUnicode` | accepted and ignored: texts are always UTF-8 over HTTP |

Any other option is refused with an error naming it. Learn documents no native query:
`Value.NativeQuery` on a ClickHouse source is refused.

## Navigation

The source is a table of databases (`Name`, `Kind = "Database"`, `Data`), each a table of its tables
and views (`Name`, `Kind = "Table"` or `"View"`, `Data`). BIcraft's Navigator writes:

```
let
    Source = ClickHouse.Database("host", 8443),
    shop_Database = Source{[Name="shop",Kind="Database"]}[Data],
    orders_Table = shop_Database{[Name="orders",Kind="Table"]}[Data]
in
    orders_Table
```

The step names are BIcraft's own; the M Desktop's Navigator writes for ClickHouse has not been
observed. The databases come from `system.databases` without `system`, `INFORMATION_SCHEMA` and
`information_schema`; a database's tables from `system.tables` without temporary tables, a table
whose engine ends in `View` (`View`, `MaterializedView`, `LiveView`, `WindowView`) being a view.
A table's columns are read with `SELECT * FROM db.t LIMIT 0`.

## Requests

Each statement is one `POST /` of the SQL text to `https://host:port/` (or `http://`), with the user
in `X-ClickHouse-User` and the password in `X-ClickHouse-Key` (never in the URL, so no log or proxy
sees it), and these URL parameters:

| Parameter | Why |
|---|---|
| `default_format=JSONCompactEachRowWithNamesAndTypes` | a line of names, a line of types, then one JSON array per row: read as it arrives |
| `database=` | the `database` argument, when given |
| `join_use_nulls=1` | a left join's missing row gives `NULL`s, as M, not the column type's default |
| `prefer_column_name_to_alias=1` | an aggregate named like a column does not hide that column in `WHERE` |
| `output_format_json_quote_64bit_integers=1`, `output_format_json_quote_decimals=1`, `output_format_json_quote_denormals=1` | 64-bit integers and decimals as JSON text, so no digit is lost to a double; infinities and NaN as text |
| `http_write_exception_in_output_format=0` | an error in the middle of an answer ends it as text, not as one more row of the format (ClickHouse's `Settings.cpp`: 23.9 and later, on by default up to 25.10); a server that does not know the setting is asked again without it |

The client follows no redirect, uses no proxy and, over HTTPS, checks the server's certificate
against the bundled roots (`BICRAFT_CLICKHOUSE_CA_FILE` replaces them with a PEM file of
CAs; `BICRAFT_CLICKHOUSE_TRUST_SERVER_CERTIFICATE=1` skips the check, for a test server only;
`BICRAFT_CLICKHOUSE_ENCRYPT=0` turns HTTPS off by default).

**Errors.** A status other than 2xx is an error, its first 64 KiB read as the message. ClickHouse's
sign-in codes (192 unknown user, 193 wrong password, 194 password required, 516 authentication
failed) and statuses 401 and 403 are credentials errors (Get data asks for the login again); any
other code is a `DataSource.Error` carrying ClickHouse's text. An exception written after the rows
have started (the status already sent) is recognised in place of a row and reported the same way.

**Bounds.** Every answer is read as it arrives, each line at most 64 MiB, at most 10 000 columns, the
rows capped by the caller (an answer with more rows than asked is an error, not a silent cut), the
whole body capped in bytes (1 GiB by default) and in time (the command timeout covers the whole
answer, so a server that drips bytes is stopped at the deadline).

## Types

`Nullable(…)` and `LowCardinality(…)` are unwrapped; the inner type gives the M type:

| ClickHouse | M type | Note |
|---|---|---|
| `String` | text | compared in folded filters |
| `FixedString`, `Enum8`, `Enum16`, `UUID`, `IPv4`, `IPv6` | text | not compared in folded filters (padding, enum order) |
| `Bool` | logical | |
| `Int8`; `Int16`, `UInt8`; `Int32`, `UInt16`; `Int64`, `UInt32` | `Int8.Type`; `Int16.Type`; `Int32.Type`; `Int64.Type` | the next signed width for unsigned types |
| `UInt64` | decimal | Learn notes Desktop does not load it as a number; BIcraft keeps every value exact |
| `Int128`, `UInt128`, `Int256`, `UInt256` | text | wider than M's numbers |
| `Float32`; `Float64` | `Single.Type`; number | a `Float32` is not compared in folded filters (single precision) |
| `Decimal(P, S)` and its sized forms | decimal | |
| `Date`, `Date32` | date | |
| `DateTime`, `DateTime64` | datetime | the column's time zone not applied; not compared in folded filters |
| `Time`, `Time64` | time | |
| `Nothing` (the type of `NULL`) | any | |
| arrays, maps, tuples, JSON and any other type | text | the JSON text ClickHouse wrote |

## SQL and folding

Folded queries (columns, filters, sorts, row limits, `Table.Group`, left joins of two tables of the
same call) and DirectQuery's grouped query are written in ClickHouse's SQL (`sql.rs`):

- **Identifiers** in backticks, a backtick or backslash escaped with a backslash; tables as
  `` `db`.`t` ``.
- **Texts** in single quotes, `'` and `\` escaped with a backslash, NUL written `\0`. Strings
  compare byte for byte, so no `COLLATE` is written.
- **Dates** as `toDate32('yyyy-mm-dd')`, years 1900 to 2299 (`Date32`'s range); a comparison with a date
  outside is not folded. Logical constants as `true` and `false`; an empty `IN` list as `1 = 0`.
- **Decimals** (`UInt64` columns too, read as decimals): a whole constant other than 0 is `toDecimal256(n, 0)`
  and a list is `toDecimal256(c, 38) IN (…)`, since a comparison may fail with the code 407 and
  an `IN` with the code 69 on a constant the column's type does not hold, and the server makes an `IN` of four
  equalities joined by `OR` (observed, 25.8). Over 50 million rows such a comparison takes 0.19 s, 0.05 s without.
- **The two zeros** are two values of a group, of a list and of a join (observed, 25.8): a `Float64` is written
  `c + 0.` there. `min` may give `NaN`, so the smallest value that is none is asked first.
- **Sorts** write `NULLS FIRST` ascending and `NULLS LAST` descending, M's order (ClickHouse puts
  nulls last both ways by default). Both place `NaN` with the nulls (observed, as its *ORDER BY* page says), so a
  `Float64` column is sorted by `isNaN(c)` first.
- **Casts** to `Nullable(Int64)` and `Nullable(Float64)`: a cast to `Int64` is an error on a null (code 349,
  observed). The sum of a whole-number column is `CAST(sum(c) AS Nullable(Int64))`,
  so its type does not depend on the column's width, and a count `CAST(count(c) AS Int64)` (`count` is a
  `UInt64`). For M's own sums an `Int64` column is added as `Decimal(38, 0)`, since `sum` wraps past 64 bits
  without an error (observed). DirectQuery's sums are 64-bit ones: a sum of an `Int64`, and any whole-number value of a
  row expression, is computed in doubles too, and is 9223372036854775807 where those say it is past or
  near the bounds, which the engine answers from the rows (since 2026-12-24, G612).
- **Wide sums** (since 2026-12-24, G612): `sum` of a `Decimal(38, s)` or a `UInt64` wraps past the digits of its type,
  without an error (observed): a decimal is multiplied by `toDecimal256(1, 0)` first, so the sum has 76 digits.
- **Conditions of a row expression** (since 2026-12-31, G612): products, sums and negations of whole numbers wrap past 64 bits, so
  a condition computes them in `Int256` (`CAST(c AS Nullable(Int256))`): `toInt64(9223372036854775807) * 2 > 5` is false (observed, 26.12.1).
- **Decimal keys** are joined as `toDecimal256(key, 38)` on both sides (since 2026-12-31, G482): two scales are brought to one
  type otherwise, an error (code 407) for a value it does not hold (observed, 26.12.1).
- **`max`** passes `NaN` over (observed): a `Float64`'s is `CASE WHEN max(isNaN(c)) = 1 THEN nan ELSE max(c) END`, by which
  DirectQuery knows to read the rows.
- **Joins** of a `Float64` key with an `Int64` or `Decimal` one are not folded (code 386, observed). Without keys, a grouped query adds `HAVING
  count(*) > 0` (no row for no rows, as M).
- **Function names** as ClickHouse documents them, since its function names are case-sensitive
  (Syntax page, above): `count`, `sum`, `min`, `max`, `coalesce`, `nullIf`, `sign`, `floor`,
  `abs`, `toDate32`, `toDecimal128`; the shared row-expression writer takes them from the dialect
  (`RowSql::function`), so the other sources keep their upper-case SQL. `CAST`, `CASE WHEN … END`,
  `IS NULL`, `IN`, `AND`, `OR`, `NOT` are SQL-standard keywords, which ClickHouse reads in any
  case.
- **Rounded products** (DAX's Currency result of a Currency by a double, `RowExpr::Round`): a
  decimal constant such as `0.0001` is a `Float64` in ClickHouse, and arithmetic between `Decimal`
  and `Float64` is not allowed, so the shared form's last step, the rounded whole number of
  ten-thousandths times `0.0001`, is written `CAST(… AS Int64) * toDecimal128('0.0001', 4)`: an
  `Int64` by a `Decimal128` of scale 4 is that exact `Decimal128` of scale 4, which holds every
  64-bit count of ten-thousandths. The rounding itself is the shared one, half away from zero in
  exact `Float64` steps (`sign`, `floor`, `abs`; ClickHouse's own `round` of a float rounds half
  to even). The engine's guard keeps a rounded value below 2^52 ten-thousandths, where the
  `Int64` cast is exact; a row past it is counted in the same query and the visual reads the
  rows.

## Credentials

`source.credentials {kind: "clickhouse", server, user, password}` (held by the session in memory,
keyed by the host alone, lower case, without scheme or port), else `BICRAFT_CLICKHOUSE_USER` and
`BICRAFT_CLICKHOUSE_PASSWORD`. The password may be empty (ClickHouse's `default` user has none), at
most 1 024 characters without control characters. It is never written, logged or returned. Privacy
levels and Data source settings use the kind `clickhouse`, keyed by the same host.

## Tested

On 2026-12-31 the random models, queries, visuals and roles were asked again of the engine of ClickHouse 26.12.1 (the `chdb` package, behind
a small HTTP front that takes the server's requests).

Against a real server (2026-12-23, ClickHouse 26.12.5.12), when `BICRAFT_CLICKHOUSE_TEST_SERVER`, `_USER`
and `_PASSWORD` are set: random folded queries over difficult tables give what they give over the rows
imported (`crates/clickhouse/tests/fake_clickhouse/real_server.rs`; [data-sources.md](data-sources.md),
*Compared on real databases*), and random DirectQuery visuals the values of the tables imported
(`crates/engine/src/direct_query_live_tests.rs`; since 2026-12-24 random models too,
[model-objects.md](model-objects.md#the-same-rows-imported-g285-2026-12-24)). Sign-in, navigation by database and table, the JSON rows,
the settings sent and SQL errors were as written; the SQL of nullable columns was not (*SQL and folding*).

Against the fake server (`crates/clickhouse/tests/fake_clickhouse.rs`): the sign-in headers
and a wrong password (code 516), navigation with and without a database, every type above, folded
filters, sorts and limits, SQL errors before and after the rows, an endless answer stopped at the row
cap, an endless answer and an over-wide row stopped at the byte cap, and a slow answer stopped by the
command timeout; the answer parser is in the fuzz smoke test (`tests/fuzz_smoke.rs`). In the engine
(`crates/engine/tests/model/clickhouse_tests.rs`) Get data to refresh, credentials, privacy level and
Data source settings; DirectQuery's grouped query equal to the rows' answer
(`direct_query_fold_tests.rs`); the Get data entry in English and French
(`crates/ui/src/tests/get_data_ui_tests.rs`).

## Not done

- ClickHouse Cloud, and HTTPS to a real server.
- `DateTime` time zones; `Int128` and wider as numbers;
  arrays, maps and tuples as M lists and records.
- A CA file added to the bundled roots rather than replacing them; client certificates; proxies.
- Native queries; foreign keys (ClickHouse has none to read).
- The Navigator's M compared with Desktop's for this connector.
