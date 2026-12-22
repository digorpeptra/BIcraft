# IBM Netezza connector (Netezza's protocol, as implemented in `crates/postgres`)

Status: client implemented 2026-12-15 (G21), **not yet tried against a real Netezza server**: no
Netezza appliance or Netezza Performance Server was available, so the protocol is implemented
from two open-source drivers' sources and tested against a scripted server of our own
(`crates/postgres/src/fake/netezza.rs`) only. `Netezza.Database(server, database, [options])`
in BIcraft's Power Query evaluator, over Netezza's own protocol on TCP, inside TLS by default,
signing in with a user name and a password. Opt-in like the other database connectors
([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["netezza"]`.

**Sources.** Microsoft Learn's page `power-query/connectors/ibm-netezza` (the function, its
arguments, the options `CreateNavigationProperties`, `HierarchicalNavigation`,
`ConnectionTimeout`, `CommandTimeout` and `NormalizeDatabaseName`, port 5480, a database
credential). IBM's `nzpy` driver ([IBM/nzpy](https://github.com/IBM/nzpy), Apache-2.0),
`nzpy/core.py` and `nzpy/handshake.py` at commits 914d6bc53be61504d4a9a69bdb41cc960361a2c3 and
80ff9e2df8 (before its 2026-12-07 hashing change), and IBM's `nzgo` driver
([IBM/nzgo](https://github.com/IBM/nzgo), MIT) `conn.go` and `handshake.go` at
a393e987f78ddbed64fd7591da0a21be7cbadd39: the handshake, the sign-in, the message layout, the
record descriptions and the value encodings below. The catalogue views `_V_TABLE` and `_V_VIEW`
from public pages about Netezza's system views (community and AWS migration pages; IBM's own
catalogue pages were not reachable). No code was ported: the Rust is written from these notes.
No black-box observation (no Desktop run: Desktop's Netezza connector needs IBM's ODBC driver).

## The function

`Netezza.Database(server as text, database as text, optional options as record)`. The server is
`host[:port]` (port 5480 by default, IPv6 in brackets). Options:

| Option | BIcraft |
|---|---|
| `ConnectionTimeout`, `CommandTimeout` | durations, as the PostgreSQL connector's |
| `NormalizeDatabaseName` | default `true`: the database name is sent in upper case, as Learn says; `false` sends it as written |
| `HierarchicalNavigation` | default `false`: one flat level (`Name` `SCHEMA.ITEM`, `Schema`, `Item`, `Kind`, `Data`); `true`: schemas, then each schema's tables and views |
| `CreateNavigationProperties` | accepted (a logical); changes nothing in the rows read |
| anything else | refused with the option's name |

Learn says the function returns tables, views and stored functions; BIcraft lists tables and
views only. `Value.NativeQuery` on a Netezza source is refused.

## Connection

Every handshake message is a big-endian `int32` length (counting itself), an `int16` opcode and
the value:

1. `CLIENT_BEGIN` (1) with handshake version 6. The server answers `N` (accepted), `M` and an
   ASCII digit (it proposes that older version, 2 to 5, which the client then sends), or `E`.
   At most 8 rounds.
2. `DB` (2) with the database as a C string; `N` or `E`.
3. `SSL_NEGOTIATE` (11) with the level: 3 (secured only) when TLS is on, 1 (unsecured only) when
   `BICRAFT_POSTGRESQL_ENCRYPT=0` turns it off. `S` then `SSL_CONNECT` (12), the TLS handshake
   (rustls with aws-lc-rs; bundled roots, `BICRAFT_POSTGRESQL_CA_FILE` and
   `BICRAFT_POSTGRESQL_TRUST_SERVER_CERTIFICATE`, the PostgreSQL connector's settings) and an
   `N` read inside TLS. A server that answers `N` or `E` to a secured request is refused: the
   client never falls back to clear text.
4. Client information, each answered `N`: `USER` (3); for versions 4 and 6 `APPNAME` (13)
   `bicraft`, `CLIENT_OS` (14) the platform's name, `CLIENT_HOST_NAME` (15) and `CLIENT_OS_USER`
   (16) empty (BIcraft does not send the machine's or the user's name); `PROTOCOL` (9) 3 and 5;
   `REMOTE_PID` (6) 0; `CLIENT_TYPE` (8) 12 (nzgo's value); `VARLENA_64BIT` (17) 1 for versions 5
   and 6; then `CLIENT_DONE` (1000), which gets no answer.
5. Sign-in: `R` and an `int32` method. 0: none needed. 5 (MD5) and 6 (SHA-256) come with a
   2-byte salt; the answer is Base64 without padding of the hash of salt then password. 3 (clear
   text) is accepted inside TLS only, refused over plain TCP before the password is sent. 1 and
   2 (Kerberos) and 4 (crypt) are refused with the reason. The password message is an `int32`
   length and a C string, without a tag byte. The server then sends `R` 0, `K`, `N` and `S`
   messages and `Z`; `E` means the sign-in was refused (a Credentials error, the password never
   in it).

**Hashing difference.** nzpy's commit of 2026-12-07 ("Fix weak sensitive data hashing") replaced
the SHA-256 answer with PBKDF2 and refuses MD5. nzgo, and nzpy before that commit, send the plain
hash. BIcraft follows the long-standing exchange both drivers shared; a server that needs the new
answer would refuse the sign-in. Unchecked against a real server.

## Queries and answers

After the handshake every message is a tag byte, an `int32` command number and an `int32`
length, then the body (`Y` adds an `int32` record length). A query is `P`, the command number and
the SQL as a C string. Two setup statements (`set nz_encoding to 'utf8'`, `set DateStyle to
'ISO'`) use command −1; queries count from 1 and wrap at 100000.

| Tag | Meaning |
|---|---|
| `P` | portal (ignored) |
| `T` | row description: `int16` count, then per column its name, type OID (`int32`), size (`int16`), modifier (`int32`), format byte |
| `X` | the binary record description (below) |
| `Y` | one binary record |
| `D` | one text row: a bitmap (most significant bit first, set = present), then each present value as an `int32` length counting itself and its text |
| `C`, `I`, `N`, `Z` | complete, empty, notice, ready |
| `E` | an error's text, reported as `Netezza: <text>` |
| `u`, `U`, `l`, `e`, `x` | external-table transfers: refused |

`X` holds nine `int32` header words (version, nulls allowed, size word, its size, fixed and
varying field counts, fixed fields' size, maximum record size, field count), nine words per
field (type, size, true size, offset, physical and logical field, nulls allowed, fixed size,
spring field), then the date style and European dates flags. A `Y` record starts with a 2-byte
little-endian length and the null bitmap (least significant bit first, set = NULL); a fixed
field sits at its offset, a varying field after the fixed fields, each preceded by a 2-byte
length counting itself and padded to an even size. Values are little-endian:

| Netezza type | M type |
|---|---|
| `BYTEINT`, `SMALLINT`, `INTEGER`, `BIGINT` | `Int64.Type` |
| `REAL`, `DOUBLE PRECISION` | `number` |
| `NUMERIC(p, s)` | `number` (up to 38 digits: 1, 2 or 4 32-bit words, most significant first, two's complement) |
| `BOOLEAN` | `logical` |
| `DATE` | `date` (days from 2000-01-01) |
| `TIME` | `time` (microseconds) |
| `TIMESTAMP` | `datetime` (microseconds from 2000-01-01; no zone) |
| `INTERVAL`, `TIME WITH TIME ZONE` | `text` |
| `CHAR`, `VARCHAR` (Latin-1), `NCHAR`, `NVARCHAR`, `JSON` (UTF-8) | `text` |
| `VARBINARY`, `ST_GEOMETRY` | `binary` |

A field whose offset or length falls outside its record, a description with more than 1600
fields, a message longer than the PostgreSQL connector's message cap or a value longer than its
value cap is an error, never a panic.

## SQL and folding

Navigation reads `SELECT SCHEMA, TABLENAME, 'TABLE' FROM _V_TABLE WHERE OBJTYPE = 'TABLE' UNION
ALL SELECT SCHEMA, VIEWNAME, 'VIEW' FROM _V_VIEW WHERE OBJTYPE = 'VIEW' ORDER BY 1, 2`; a
table's columns come from `SELECT * FROM "S"."T" LIMIT 0`. Column selection, row filters
(comparisons, `and`/`or`/`not`, `null` tests, text functions as in PostgreSQL's dialect, dates as
`CAST('…' AS DATE)`) and row limits (`LIMIT n`) fold into one `SELECT`. Sorts, groupings and joins
do not fold: the evaluator runs them on the rows read.

## Credentials

`source.credentials {kind: netezza, server, user, password}` keeps a user and password for the
session in memory (never written, journaled, logged or returned); without one the connector reads
`BICRAFT_NETEZZA_USER` and `BICRAFT_NETEZZA_PASSWORD`. Credentials are kept by `host:port` in
lower case. Privacy levels and Data source settings name the source `netezza`.
`source.navigate {kind: netezza, server, database}` lists the flat Navigator. There is no Get
data entry yet.

## Tests

`crates/postgres/tests/fake_pg/netezza.rs` against the fake server: sign-in with SHA-256 and MD5,
the TLS and plain paths, version negotiation, the flat and hierarchical Navigators, every type
above read from binary records and text rows, a folded query's SQL, refusals (a wrong password,
clear text over plain TCP, Kerberos, a server without TLS) and hostile answers (a field outside
its record, an endless result, oversized messages). `tests/fuzz_smoke.rs` feeds mutated messages
to the decoders.
