# Exasol connector (Exasol's WebSocket API, as implemented in `crates/exasol`)

Status: client implemented 2026-12-13 (G21), **not yet tried against a real Exasol server**: no
Exasol server was available, so the protocol is implemented from Exasol's public documentation
and tested against a scripted server of our own (`crates/exasol/src/fake.rs`) only.
`Exasol.Database(server, encrypted)` in BIcraft's Power Query evaluator, over Exasol's JSON API
on a WebSocket, on TCP, encrypted with TLS when `encrypted` is `"Yes"`, signing in with a user
name and a password encrypted with the server's RSA key. Opt-in like the other database
connectors ([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["exasol"]`.

**Sources.** Exasol's protocol documentation, [exasol/websocket-api](https://github.com/exasol/websocket-api)
(MIT licence; documentation only, no driver code in it), read on 2026-12-13: `WebsocketAPIV1.md`,
`WebsocketAPIV3.md` and the command pages `loginV3`, `executeV1`, `fetchV1`, `closeResultSetV1`,
`disconnectV1` (message fields, the sign-in sequence, the RSA PKCS #1 v1.5 password encryption in
Base64, the result-set shape, the error shape, session attributes, the 64 MiB `numBytes` cap of
`fetch`). Exasol's SQL reference on docs.exasol.com (`SELECT`: `LIMIT`, `ORDER BY … NULLS
FIRST | LAST`, `DATE'…'`; the system views `EXA_ALL_TABLES`, `EXA_ALL_VIEWS`, `EXA_ALL_SCHEMAS`).
Microsoft Learn's page `power-query/connectors/exasol` (the function and its two arguments, the
sample server texts `192.168.80.11..15:8563` and `DSN=exa-one`, `encrypted` `"Yes"`/`"No"`).
RFC 6455 (WebSocket framing and handshake) and RFC 8017 §7.2.1 (RSAES-PKCS1-v1_5). No driver's
source (pyexasol, the Go or JDBC drivers) was read; no code was ported.

## The function

`Exasol.Database(server as text, encrypted as text)`: both arguments required (Desktop
2.159's `#shared` gives 2 to 2, `crates/mlang/tests/oracle/m_signatures.json`). Learn calls the
first one the connection string and the second one takes `"Yes"` or `"No"` (BIcraft ignores the
case; anything else is refused). Learn lists DirectQuery only as the connector's mode; BIcraft
also previews, loads and refreshes import tables over it (its own choice).

**Server text.** Exasol's host list (BIcraft's reading of Learn's sample): hosts separated by
commas, each a name or a range `prefix<a>..<b>suffix` (`192.168.80.11..15` is five hosts, at most
64 in all), each optionally followed by `/<fingerprint>`, the SHA-256 of its TLS certificate in
64 hexadecimal digits; then `:port`, default 8563 (Learn's sample). BIcraft tries the hosts in the
order written and keeps the first that accepts the TCP connection (no random choice, no
load-balancing). An ODBC data source name (`DSN=…`) is refused: BIcraft reads no ODBC
configuration. Credentials and privacy levels key a server by its host list as written (ranges
kept, fingerprints dropped) and port, lower case (`exa1..3,b:8563`).

## Navigation

By `Name` and `Kind` (BIcraft's reading, as Vertica and Amazon Redshift navigate; Learn does
not show Exasol's Navigator): the root lists the schemas (`Kind` `Schema`) that hold a table or
view the user may read; a schema lists its tables (`Table`) and views (`View`). One statement
gives both levels:

```sql
SELECT TABLE_SCHEMA, TABLE_NAME, 'TABLE' FROM SYS.EXA_ALL_TABLES
UNION ALL SELECT VIEW_SCHEMA, VIEW_NAME, 'VIEW' FROM SYS.EXA_ALL_VIEWS ORDER BY 1, 2
```

A navigation query is `Source{[Name="SHOP",Kind="Schema"]}[Data]{[Name="ORDERS",Kind="Table"]}[Data]`.
`Value.NativeQuery(Source, sql, null, [EnableFolding=false])` on the root runs a statement as
written; parameters and `EnableFolding = true` are refused (`execute` binds none).

## Connection

1. **TCP** to the first host that answers (connect timeout 15 s), then **TLS** when `encrypted`
   is `"Yes"`: the rustls client shared by the wire connectors, the bundled Mozilla roots plus
   `BICRAFT_EXASOL_CA_FILE`, or any certificate with `BICRAFT_EXASOL_TRUST_SERVER_CERTIFICATE=1`.
   A host with a fingerprint accepts exactly the certificate whose DER bytes have that SHA-256,
   whoever signed it (the handshake's signatures are still checked). With `"No"`, no TLS: only
   the password is protected (RSA).
2. **WebSocket handshake** (RFC 6455 §4.1): `GET /` with `Host: host:port`, `Upgrade: websocket`,
   `Connection: Upgrade`, a random 16-byte `Sec-WebSocket-Key`, version 13. The answer must be
   `101` with `Upgrade: websocket`, `Connection: Upgrade` and the right `Sec-WebSocket-Accept`
   (base64 of the SHA-1 of the key and RFC 6455's GUID); no extension is accepted. The answer's
   head is read up to 16 KiB.
3. **Frames.** Every message is a text frame; the client masks each frame with a fresh random key,
   and refuses masked server frames, reserved bits, unknown opcodes, fragmented or oversized
   (over 125 bytes) control frames and text that is not UTF-8. A server message may come in
   fragments. A ping is answered with a pong of the same payload, a pong is skipped (Exasol sends
   them as a heartbeat during long statements), a close ends the connection. Compression is not
   asked for (`useCompression: false`), so a binary message is a protocol error.
4. **Sign-in.** `{"command":"login","protocolVersion":3}` (version 3: Exasol 7.1 and later); the
   answer's `publicKeyModulus` and `publicKeyExponent` (hexadecimal; Exasol documents a 1024-bit
   key, BIcraft accepts 1024 to 8192 bits) give the RSA key. The second message holds
   `username`, `password` (the UTF-8 password encrypted with RSAES-PKCS1-v1_5, random non-zero
   padding, then Base64), `useCompression: false`, `clientName`/`driverName` `BIcraft`,
   `clientOs`, `clientVersion`, `clientRuntime`, and the session attributes `autocommit: true`
   and `queryTimeout` (the command timeout in seconds, so the server stops a statement too). Its
   answer must hold a `sessionId`. Any error answer to it is a credentials error.
5. **Statements.** `{"command":"execute","sqlText":…}`. The answer's `results` must hold one
   `resultSet` (a `rowCount` is "the statement returned no rows"): `columns` (`name`,
   `dataType`), `numColumns`, `numRows`, `numRowsInMessage`, `data`, and `resultSetHandle` when
   rows remain. `data` holds the rows **column by column** (one array per column, each of
   `numRowsInMessage` values), as the API's prose says; its JSON outline is ambiguous, and no
   real server has confirmed it. Further rows come from `{"command":"fetch","resultSetHandle",
   "startPosition","numBytes"}` (`startPosition` the rows read so far, `numBytes` 5 MiB), whose
   answer gives `numRows` and `data`, until `numRows` of the result set; then
   `{"command":"closeResultSet","resultSetHandles":[h]}`. A source that is dropped sends
   `{"command":"disconnect"}` and a close frame, waiting at most 2 s for the answer.
6. **Errors.** `{"status":"error","exception":{"text","sqlCode"}}` becomes `DataSource.Error`
   "Exasol: SQL error 42000: …"; `08004` and class `28` are credentials errors.

**Bounds** ([fuzzing.md](../dev/fuzzing.md#servers-that-never-stop-database-clients)): each message
at most 256 MiB over all its fragments (a frame announcing more is refused before any read), a
text value at most 64 MiB, at most 100 000 control frames while one message is awaited, the
whole statement (every fetch included) within the command timeout (10 minutes) however slowly
the server sends (`bicraft_data::wire::Timed`, under TLS), the sign-in within the connect and
command timeouts; a fetch that answers no rows before the end, more rows than announced, or
columns of different lengths is a protocol error.

## Types

BIcraft's reading (the API names the types and their attributes but not their JSON encodings, so
the reader accepts a number as a JSON number or as text):

| Exasol `dataType.type` | M type | value |
|---|---|---|
| `DECIMAL` with scale 0 and precision ≤ 18 (`INTEGER`, `SMALLINT`, …) | `Int64.Type` | a whole number |
| other `DECIMAL(p, s)` (`BIGINT` is `DECIMAL(36, 0)`) | `Decimal.Type` | exact text, no exponent |
| `DOUBLE` | `Number.Type` | finite only |
| `BOOLEAN` | `Logical.Type` | `true`/`false` |
| `CHAR`, `VARCHAR` | `Text.Type` | as sent |
| `DATE` | `Date.Type` | `yyyy-mm-dd`, checked against the calendar |
| `TIMESTAMP`, `TIMESTAMP WITH LOCAL TIME ZONE` | `DateTime.Type` | `yyyy-mm-dd hh:mm:ss[.f…]` (up to 9 digits), cut to the millisecond; the local-time-zone type in the session's zone, without an offset |
| `INTERVAL YEAR TO MONTH`, `INTERVAL DAY TO SECOND`, `HASHTYPE`, `GEOMETRY`, any other | `Text.Type` | the text Exasol sends (`+01-02`, `+04 03:02:01.000`, hexadecimal, WKT) |

## SQL and folding

Identifiers double-quoted, `LIMIT n`, `DATE'yyyy-mm-dd'`, `TRUE`/`FALSE`, `ORDER BY … ASC NULLS
FIRST` / `DESC NULLS LAST` (M's order; Exasol's default puts NULLs last both ways), left joins in
derived tables, `GROUP BY` for DirectQuery's grouped query, `HAVING COUNT(*) > 0` without keys, a
limit of 0 as an outer `WHERE 1 = 0`. A table's columns come from `SELECT * FROM t WHERE 1 = 0`.
Differences from SAP HANA's dialect, which this one is written beside:

- Exasol's integers are `DECIMAL(p, 0)` and a `SUM` of `DECIMAL(p, s)` is `DECIMAL(36, s)`: sums
  are not cast to `BIGINT` first.
- Row expressions cast to `BIGINT` (`DECIMAL(36, 0)`) and `DOUBLE PRECISION` (Exasol's name of the
  type; HANA writes `DOUBLE`).
- Exasol stores the empty text as NULL, so text columns are not comparable (no text filter
  folds), and a folded text constant `''` is refused rather than sent.
- Statements are run with `execute` as text: no parameters.

## Credentials

`source.credentials {kind: exasol, server, user, password}` keeps them in the session's memory;
else `BICRAFT_EXASOL_USER` and `BICRAFT_EXASOL_PASSWORD`. Never logged, displayed or written.
The user name is 1 to 128 characters; `source.credentials` refuses a password over 117 bytes,
what one RSA block of the documented 1024-bit key holds. Privacy levels and Data source settings
key the server as credentials do.

## Tested

Against the fake server only (`crates/exasol/tests/fake_exasol.rs`): the RSA sign-in (the fake
decrypts the password with its test key) and a wrong password refused as a credentials error;
every type of the table above with its NULLs; navigation, the folded `SELECT` and a model load
through `load_m_with`; `Value.NativeQuery`; 2 500 rows over an answer and two fetches, then the
handle closed; pings answered and fragmented answers; SQL errors, a row count, garbage and a bad
`Sec-WebSocket-Accept`; endless continuation frames and a frame announcing 2^62 bytes (stopped
at the message cap), endless pongs (stopped at the control-frame bound), an answer sent a byte
every 20 ms (stopped at the command timeout); plain TCP for `"No"`, TLS refused by a plain
server, an untrusted certificate refused, a pinned fingerprint accepted and a wrong one refused,
the first reachable host of a list used. Unit tests cover the JSON reader, the frame reader, the
handshake checks, RSA padding (decrypted with the test key), the server texts, the types and the
SQL. `tests/fuzz_smoke.rs` and the cargo-fuzz target `exasol_replies` mutate server streams.
In the engine (`crates/engine/tests/model/exasol_tests.rs`): credentials, the Navigator,
preview, load, refresh, Data source settings and privacy levels, folding indicators and native
queries, and the refusals (no credentials, a wrong password, readers, server mode without
network); DirectQuery's grouped query answers as the row path does
(`exasol_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by`). In the app,
Get data's Exasol entry (`get_data_exasol_signs_in_lists_and_previews`).

## Not done

- No real Exasol server: the column-major `data`, the JSON encodings of values and the
  navigation are BIcraft's readings until a server confirms them.
- No compression (`useCompression`), no `feedbackInterval`, no metadata commands (`getSchemas`,
  `getTables`), no prepared statements, no Kerberos or OpenID sign-in.
- Hosts are tried in order, not shuffled; no fallback after a failed TLS or sign-in on one host.
