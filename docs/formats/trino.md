# Starburst connector (Trino's client protocol, `crates/trino`)

Status: implemented 2026-12-14 (G21), `StarburstAad.Contents` 2026-12-15, from the sources below, and tested against the
scripted coordinator of `crates/trino/src/fake.rs`; run against a real Trino 484 (the public container image,
plain HTTP, a user without a password) since 2026-12-23 (G482, *Tested*). Starburst Enterprise was not reached.
`StarburstPresto.Contents(Host, Port [, options])` and, since 2026-12-15,
`StarburstAad.Contents(Host, Port [, options])` (Starburst secured by Microsoft Entra ID) in
BIcraft's Power Query evaluator, over Trino's HTTP client protocol (Starburst Enterprise is a Trino
distribution), HTTPS unless the caller turns encryption off, signing in with a user name and
password (basic authentication) or a user name alone, and for `StarburstAad.Contents` with an
access token (`Authorization: Bearer`). Opt-in like the other database connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["starburst"]` (CLI `--allow-connector
starburst`).

**Sources.** Microsoft Learn's page `power-query/connectors/starburst-presto` (*Starburst*, updated
2026-10-09: data source kind `StarburstPresto`, the function with a required `Host` text and `Port`
number (443 in its example) and an optional options record with `Role`, `Catalog` (restricts the
Navigator to one catalog), `UseSystemProxy` (`No` by default) and `ExtraConnectionString` (the
driver's non-credential properties, `AllowSelfSignedServerCert=1;Min_TLS=1.2` in its example);
Import and DirectQuery; sign-in by password, access token, Kerberos or OAuth; the Navigator by
catalog then table; no default port stated, no M example). Its sibling page
`power-query/connectors/starburst` (*Starburst secured by Entra ID*, updated 2026-10-09, read on
2026-12-15: data source kind `StarburstAad`; sign-in by access token (JWT), Microsoft Entra ID or
password; the same `Host`, `Port` and options, `Role` described as the system role to enter;
Entra single sign-on for DirectQuery only; no Kerberos or OAuth). Trino's `security/jwt` page (a
JSON Web Token sent as `Authorization: Bearer`, the user taken from the token) and the client
protocol's `X-Trino-Role` request and `X-Trino-Set-Role` response headers, whose value the protocol
page does not spell out: BIcraft sends back what the coordinator answered to `SET ROLE`.
Trino's public documentation (trino.io, Trino 484, read on 2026-12-14; Trino is Apache-2.0):
`develop/client-protocol` (`POST /v1/statement` with the SQL as body; the `X-Trino-User`,
`X-Trino-Source`, `X-Trino-Catalog` and `X-Trino-Schema` request headers, needed on the first
request only; the `QueryResults` page with `id`, `nextUri`, `columns`, `data`, `updateType`,
`error`; following `nextUri` with `GET` until it is absent; `DELETE` on `nextUri` to stop a query;
`502`, `503`, `504` retried after 50–100 ms, `429` after `Retry-After`; any other status a
failure; `status` for humans only), `language/types` (the type names), `security/password-file`
(password authentication requires TLS) and the `SHOW CATALOGS` and `information_schema` pages. The
protocol page does not say how each type's values are written in `data`: the shapes below are
BIcraft's reading, checked against its own fake only. No code was read or copied; no GPL source
was read.

## The function

`StarburstPresto.Contents(Host, Port [, options])` and `StarburstAad.Contents(Host, Port [,
options])` (two or three arguments, as the M signatures list; the same arguments and options). `Host` is a host name or address, an `http://` or `https://` prefix and a trailing `/`
dropped; `Port` a whole number from 1 to 65535 (the Get data entry's default: 443, Learn's
example; a `host:port` server text gives it too). `options` is a record:

| Option | Effect |
|---|---|
| `Catalog` | the Navigator lists this catalog alone; sent as `X-Trino-Catalog` |
| `Role` | a role name (at most 255 characters, no control character): `SET ROLE "role"` runs before the first statement, and every later statement sends back the coordinator's `X-Trino-Set-Role` answer as `X-Trino-Role` (no answer: an error) |
| `UseSystemProxy` | `No` (or empty, `false`) only: BIcraft connects directly, `Yes` is refused |
| `ExtraConnectionString` | `Key=Value;…`: `AllowSelfSignedServerCert=0/1` (trust any certificate), `SSL=0/1` (plain HTTP or HTTPS), `Min_TLS=1.0/1.1/1.2` (rustls negotiates TLS 1.2 or 1.3; `1.3` is refused); any other property is refused by name |

Any other option is refused with an error naming it. `Value.NativeQuery` is refused (Learn
documents no native query).

## Navigation

The source is a table of catalogs (`Name`, `Kind = "Database"`, `Data`), each a table of its schemas
(`Kind = "Schema"`), each a table of its tables and views (`Kind = "Table"` or `"View"`). Learn names
only catalogs and tables; the kinds are BIcraft's reading (the ones Power Query's ODBC navigators
use), not compared with Desktop. BIcraft's Navigator writes:

```
let
    Source = StarburstPresto.Contents("sb.example.com", 443),
    tpch_Database = Source{[Name="tpch",Kind="Database"]}[Data],
    sf1_Schema = tpch_Database{[Name="sf1",Kind="Schema"]}[Data],
    orders_Table = sf1_Schema{[Name="orders",Kind="Table"]}[Data]
in
    orders_Table
```

with `[Catalog="tpch"]` as third argument when a catalog is typed. The listings: `SHOW CATALOGS`;
`SELECT schema_name FROM "c"."information_schema"."schemata"` (without `information_schema`);
`SELECT table_name, table_type FROM "c"."information_schema"."tables" WHERE table_schema = '…'`
(`VIEW` a view, anything else a table); a table's columns from
`"c"."information_schema"."columns"` in `ordinal_position` order (none: the table does not
exist, an error).

## Requests

Each statement is one `POST /v1/statement` (the SQL as UTF-8 text), then a `GET` on each page's
`nextUri` until a page has none. The first carries `X-Trino-Client-Capabilities: PARAMETRIC_DATETIME`: without it
Trino 484 rounds dates and times to the millisecond (`11:59:59.999999` comes as `12:00:00.000`, and the last
microsecond of 9999 in the year 10000; observed on 2026-12-23). Every request carries `X-Trino-User`, `X-Trino-Source: bicraft`
and, with a password, `Authorization: Basic …`; with an access token (`StarburstAad.Contents`),
`Authorization: Bearer …` and no `X-Trino-User` (the token names the user). The first also
carries `X-Trino-Catalog` when the options name one, and `X-Trino-Role` after a `Role`. A password
or token is sent over HTTPS only (Trino accepts them only over TLS); over plain HTTP
(`BICRAFT_STARBURST_ENCRYPT=0`, `SSL=0`) a credential with a password, or a token, is refused
before anything is sent, and a user alone is sent. The tests set `Settings::password_over_http` to reach
the plain-HTTP fake.

Bounds: one deadline from the `POST` to the last byte of the last page (the command timeout, 10
minutes by default), each page at most 64 MiB, all pages together at most 1 GiB, the rows at the
caller's cap, at most 10 000 columns. A query stopped early (a cap, the deadline, an error while
handing the rows on) is cancelled with a `DELETE` on its last `nextUri` (5 s at most, its answer
not read). `429`, `502`, `503` and `504` are retried after 100 ms (`Retry-After`, capped at 1 s),
50 times at most. No redirect, no proxy, and a `nextUri` on another scheme, host or port than the
server's is refused (neither followed nor cancelled): requests carry the credentials to the server
the query names only. A coordinator behind a proxy that names itself otherwise in `nextUri` is
therefore refused; Trino's forwarded-header setting fixes that on the server.

Errors: `401` or `403` is a credentials error (with a token: the token was refused or has expired;
the token never appears in a message); a page's `error` (`errorName`, `message`) a catchable
`DataSource.Error` (`Starburst: TABLE_NOT_FOUND: …`); another status a network error naming it.

## Types

| Trino | M | Value in `data` | Filters fold |
|---|---|---|---|
| `varchar`, `varchar(n)` | text | string | yes |
| `char(n)` | text | string (padded) | no (padded comparison) |
| `boolean` | logical | `true`/`false` | yes |
| `tinyint`, `smallint`, `integer`, `bigint` | `Int8`…`Int64` | number | yes |
| `decimal(p,s)` | decimal | string | yes |
| `double` | double | number, `"NaN"`, `"Infinity"`, `"-Infinity"` | yes |
| `real` | single | as `double` | no (single precision) |
| `date` | date | `"yyyy-mm-dd"` (years 0000–9999) | yes |
| `time(p)` | time | `"hh:mm:ss[.f…]"` (up to 12 digits, milliseconds kept) | no |
| `timestamp(p)` | date-time | `"yyyy-mm-dd hh:mm:ss[.f…]"` | no |
| `timestamp(p) with time zone` | date-time-zone | `"… UTC"` or `"… ±hh:mm"`, asked at the value's own offset (below) | no |
| `varbinary` | binary | base64 string | no |
| `time with time zone`, `json`, `uuid`, `ipaddress`, intervals, `array`, `map`, `row`, others | text | the value's JSON text | no |
| `unknown` (a `NULL` column) | any | `null` | no |

## SQL and folding

Folded queries and DirectQuery's grouped query are written by `crates/trino/src/sql.rs` through the
shared writer (`bicraft_data::sql_text`, `RowSql`). Trino's dialect, where it differs:

| Point | Trino | Written |
|---|---|---|
| Identifier quoting | double quotes, `"` doubled; every name folded to lower case, quoted or not | `"c"."s"."t"` |
| Text literals | `'…'`, `'` doubled, no backslash escapes; Unicode literals `U&'…'` | plain, or `U&'…\0000…'` (backslash doubled) for a text holding NUL |
| Decimal literals | `0.0001` is an exact `DECIMAL` | Currency rounding `… * 0.0001`, as PostgreSQL |
| Double literals | `1.5` is a `DECIMAL`; `1.5e0` a `DOUBLE` | `CAST(1.5e0 AS double)` |
| `CAST` | `bigint`, `double`; decimal or double to `bigint` rounds half away from zero | only whole values cast to `bigint` (the Currency's ten-thousandths, a rounding's floor) |
| Dates | `DATE 'yyyy-mm-dd'` | years 0000–9999, others refused |
| String comparison | code points, no collation, no `COLLATE` | nothing written |
| NULL ordering | nulls last both ways by default | `ASC NULLS FIRST`, `DESC NULLS LAST` (M's order) |
| `NaN` | first in a sort both ways, passed over by `max`, equal to nothing in a join (observed) | a `double` is sorted by `is_nan(c)` first; its maximum (DirectQuery's too since 2026-12-24, G612) is `CASE WHEN bool_or(is_nan(c)) THEN nan() ELSE MAX(c) END`; two `double` keys are not joined |
| `SUM` past 64 bits | an error | M's sums add a `bigint` as `decimal(38, 0)`; DirectQuery's stay `bigint` |
| Function names | case-insensitive | upper case, as elsewhere |
| Empty `IN` | not allowed | `1 = 0` |
| `SUM` of whole numbers | `bigint` already | the shared `CAST(… AS bigint)` kept |
| Row limit | `LIMIT n` | `LIMIT n` |
| A moment of a named zone | sent as `2020-10-25 02:30:00 Europe/Paris`, which does not say which of the two hours of a clock turned back it is | `at_timezone(c, substr(format_datetime(c, 'ZZ'), 1, 6)) AS c`: the same moment at its own offset, cut to the minute (`+00:09:21` in Paris before 1911) |

The connector folds sorts, groupings, row expressions (products, Currency rounding) and left joins
of tables of the same call (`folds_text_order` stays off). DirectQuery's grouped query was compared
with the rows' values on the fake's SQL evaluator (`crates/engine/src/direct_query_fold_tests.rs`,
`mod trino`), and on Trino since 2026-12-23 (*Tested*).

## Credentials

`source.credentials {kind: starburst, server, user, password?}` keeps a user and password in memory
for the host (any port), never in the file; without one, `BICRAFT_STARBURST_USER` (and
`BICRAFT_STARBURST_PASSWORD`, optional). `BICRAFT_STARBURST_ENCRYPT=0` connects over plain HTTP,
`BICRAFT_STARBURST_TRUST_SERVER_CERTIFICATE=1` accepts any certificate, `BICRAFT_STARBURST_CA_FILE`
names PEM CA certificates.

`StarburstAad.Contents` first looks for an access token for the host: the one
`source.credentials {kind: starburst, server, authentication: token, token}` kept in memory (used as
given until it expires), else the access token of the host's Microsoft Entra sign-in
(`source.sign_in {kind: starburst, server, scope}`, renewed with its refresh token; the scope is the
coordinator's own Entra application's, so it has no default). Without either, it signs in with the
user name and password, as `StarburstPresto.Contents`, which never sends a token. A sign-in
replaces what `source.credentials` kept for the host. Kerberos and OAuth are not supported.

## Tested

**Trino 484 over TLS with a password file** (2026-12-31, G1307; `oracles/real-servers/trino.sh` starts it, tests in `crates/trino/tests/fake_trino/real_server.rs`): the certificate checked against a
given one and refused without it, the sign-in, a wrong password told without showing it; catalogs, schemas, a table and a view; every type of the table above at its edges (38 digits, `0001-01-01`, a moment of 1850
to the microsecond, the hour of October turned back in Paris, a time zone of -05:30, accents, an emoji, empty and null texts, a text of 600 KB) as Trino's own `to_iso8601` and casts show them; a million rows with a
moment of a named zone; a table that is not there; a statement stopped at its command timeout and gone from `system.runtime.queries`. Random folded queries of seeds drawn that day, and a fixed list of steps on
`NaN`, the infinities and `-0`, give what they give over the rows imported. Not met: Starburst Enterprise, an access token, `Role`, a catalog other than `memory`.

Against a real Trino 484 (2026-12-23), when `BICRAFT_STARBURST_TEST_SERVER` and `_USER` are set: random folded
queries over difficult tables of its `memory` catalog give what they give over the rows imported
(`crates/trino/tests/fake_trino/real_server.rs`; [data-sources.md](data-sources.md), *Compared on real
databases*), and random DirectQuery visuals the values of the tables imported
(`crates/engine/src/direct_query_live_tests.rs`; since 2026-12-24 random models too,
[model-objects.md](model-objects.md#the-same-rows-imported-g285-2026-12-24)). The paging, the listings and the shapes of the values
were as read here, but for the rounding above.

Against BIcraft's fake coordinator (`crates/trino/tests/fake_trino.rs`): the basic
authentication header on every request, `nextUri` paging over several pages, the navigation
statements, every type above, query errors, a `401`, a `503` retried, a `nextUri` on another host
refused, a password over plain HTTP refused, and hostile answers: pages that never end (with rows:
the row and byte caps; without: the deadline), a page sent a byte at a time (the deadline), a page
larger than the byte cap, each followed by its `DELETE`; for `StarburstAad.Contents`, the bearer
token on every request without a user, `SET ROLE` once and `X-Trino-Role` after it, the user name
and password when there is no token, a refused or expired token (never shown), a token over plain
HTTP refused, and an undocumented `ExtraConnectionString` key refused by name. The engine tests
(`crates/engine/tests/model/starburst_tests.rs`) run Get data to refresh for both functions (the
token from `source.credentials`), the UI test the Get data entry; `tests/fuzz_smoke.rs` and the cargo-fuzz target `trino_pages` mutate the pages.

## Not done

A real Starburst Enterprise; a Get data entry and a Data source settings sign-in button for
*Starburst secured by Entra ID* (`source.navigate {kind: starburst_entra}` and `source.sign_in {kind:
starburst}` run, the panels do not offer them yet); DirectQuery single sign-on; Kerberos, OAuth;
`Role` compared with a real coordinator; the spooling protocol
(`X-Trino-Query-Data-Encoding`); session properties and the other `X-Trino-Set-*` answer headers
(no other statement BIcraft sends changes the session); the Navigator's kinds and M compared with Desktop.
