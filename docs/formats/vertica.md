# Vertica connector (Vertica's client protocol, as implemented in `crates/postgres`)

Status: implemented 2026-12-13 (G21), **not yet tried against a real Vertica server**: no Vertica
server was available, so the protocol is implemented from the sources below and tested against
the scripted PostgreSQL server of `crates/postgres/src/fake.rs` in its Vertica mode only.
`Vertica.Database(server, database [, options])` in BIcraft's Power Query evaluator, over Vertica's
derivative of the PostgreSQL frontend/backend protocol (version 3), encrypted with TLS unless the
caller turns that off, signing in with a user name and password. It is a mode of the PostgreSQL
connector's client (`PostgresConnector::vertica`), with credentials of its own. Opt-in like the
other database connectors ([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["vertica"]` (CLI `--allow-connector vertica`).

**Sources.** Microsoft Learn's page `power-query/connectors/vertica-database` (the function
`Vertica.Database(server, database, optional options)`, the options `ConnectionTimeout` and
`CommandTimeout`, Basic authentication only, Import and DirectQuery, the Navigator by schema; it
names no native query and no port). The Apache-2.0 Python client
[vertica-python](https://github.com/vertica/vertica-python), read on 2026-12-13 at its `master`
branch (commit `1395e62d`): the startup message and its parameters
(`vertica/messages/frontend_messages/startup.py`), the authentication codes and the SHA-512 answer
(`backend_messages/authentication.py`, `frontend_messages/password.py`), the row description
layout (`backend_messages/row_description.py`), the type ids and text formats (`datatypes.py`,
`vertica/deserializer.py`), and the protocol version handshake (`vertica/connection.py`); facts
only, no code copied (`THIRD_PARTY_NOTICES.md`). Vertica's catalogue (`v_catalog.tables` and
`v_catalog.views`, their `is_system_table`, `is_temp_table` and `is_system_view` columns) and its
SQL (double-quoted identifiers, `LIMIT`, `CAST('…' AS DATE)`, `CHR`) follow Vertica's public SQL
reference as known: its documentation site did not answer the tools used on 2026-12-13, so these
must be checked against it, or a real server, before the first connection. No GPL source
(protocol dissectors, other clients) was read; no code was ported.

## The function

`Vertica.Database(server, database [, options])`: `server` is `host` or `host:port` (default port
5433, Vertica's client port; an IPv6 address in brackets), `database` a name of 1 to 128 bytes.
The options record takes `ConnectionTimeout` and `CommandTimeout` (durations, or `null`), as
Learn lists them; any other field is refused with an error naming it. Learn documents no native
query: `Value.NativeQuery` on a Vertica source is refused.

## Navigation

As Desktop's Navigator for this connector is by schema, the source is a table of the database's
schemas (`Name`, `Kind = "Schema"`, `Data`), each a table of its tables and views (`Name`,
`Kind = "Table"` or `"View"`, `Data`). bicraft's Navigator writes:

```
let
    Source = Vertica.Database("host", "db"),
    public_Schema = Source{[Name="public",Kind="Schema"]}[Data],
    orders_Table = public_Schema{[Name="orders",Kind="Table"]}[Data]
in
    orders_Table
```

The step names are bicraft's own (as for MariaDB); the M Desktop's Navigator writes for Vertica
has not been observed. The listing is one statement over `v_catalog.tables` (without system and
temporary tables) and `v_catalog.views` (without system views), ordered by schema and name.

## Connection

The same TCP and TLS path as PostgreSQL (the `SSLRequest`, then rustls; the settings and CA file
of `BICRAFT_POSTGRESQL_CA_FILE`, `BICRAFT_POSTGRESQL_TRUST_SERVER_CERTIFICATE` and
`BICRAFT_POSTGRESQL_ENCRYPT`), the same bounded reads, sign-in deadline and command timeout. What
differs from PostgreSQL:

| | PostgreSQL | Vertica (as sent and read by bicraft) |
|---|---|---|
| Startup version | 3.0 (`0x00030000`) | 3.5 (`0x00030005`), then a `protocol_version` parameter carrying the version asked for, 3.16, as four big-endian bytes |
| Startup parameters | `user`, `database`, … | `user`, `database`, `client_label`, `client_type`, `client_version`, `autocommit = on`, `binary_data_protocol = 0`, `protocol_features = {"request_complex_types":false}`, `protocol_compat = VER`, `auth_category = User`; no host, OS user or process id |
| Answer | — | `ParameterStatus protocol_version` (decimal), during sign-in or after it |
| Sign-in | cleartext, MD5, SCRAM-SHA-256 | cleartext (inside TLS only), MD5 (code 5, and Vertica's hash code 65541, the same answer), SHA-512 (codes 65536 and 66048: a 4-byte salt and a 16-byte user salt; the answer is `"sha512"` + hex(SHA-512(hex(SHA-512(password + user salt)) + salt))); code 9 (expired password) refused with a message, code 11 (grace period) ignored |
| Row description | per field: name, table oid (u32), attnum, type oid, size, typmod, format | a pool of type ids first (count, then base id and name each); per field: name, table oid (u64; when not 0, schema and table names follow), attnum (u16), a parent attnum only when complex types are on, a flag (1: the type is an index in the pool), the type id, size (i16), nullable (u16), identity (u16), typmod (i32), format (u16) |
| Statements | extended query (binary results) | simple queries only, results in text; each statement commits (`autocommit = on`), so a pooled connection waits outside a transaction |
| Columns of a table | `Describe` of the prepared statement | `SELECT * FROM t LIMIT 0` as a simple query, any row refused |

Vertica's other messages (`CommandDescription 'm'`, `EndOfBatch 'J'`) answer the extended and
copy paths bicraft does not use.

## Types

Vertica's type ids map to the PostgreSQL types bicraft already decodes:

| Vertica id | Type | Read as |
|---|---|---|
| 5 | BOOLEAN | `t` / `f` |
| 6 | INTEGER (64-bit) | whole number |
| 7 | FLOAT | number |
| 8, 9, 115 | CHAR, VARCHAR, LONG VARCHAR | text |
| 10, 11, 12, 13 | DATE, TIME, TIMESTAMP, TIMESTAMPTZ | date, time, datetime, datetimezone |
| 16 | NUMERIC | decimal |
| 17, 116, 117 | VARBINARY, LONG VARBINARY, BINARY | binary, from Vertica's escape format (`\\` and `\ooo` octal) |
| 20 | UUID | text |

Intervals (14, 114), TIMETZ (15), the unknown type (4) and any other id are read as their text,
as PostgreSQL's intervals and other types are, and never compared in a folded condition. Complex
types (rows, arrays, sets: 300–302, 1505–1522, 2705–2722) are never asked for
(`request_complex_types` is off).

## SQL and folding

Folded queries and DirectQuery's grouped query go through the PostgreSQL dialect where Vertica's
SQL agrees (double-quoted identifiers, `LIMIT`, `CASE`, `COALESCE`, `CAST(… AS bigint)`, `double
precision`, `LEFT JOIN`, `GROUP BY`), with these differences, each in `sql.rs`:

- **Dates**: `CAST('yyyy-mm-dd' AS DATE)`, not `make_date`.
- **Texts with a backslash**: the backslash is written `CHR(92)` between quoted parts, as for
  Amazon Redshift.
- **Text comparisons**: written without `COLLATE`, which Vertica has no clause for; the lists of
  the source's values the evaluator's comparison keeps are compared under the database's
  collation, which by default (locale `en_US@collation=binary`) compares byte for byte. A
  database whose locale compares otherwise would answer differently: not checked.
- **Sorts** are not folded: where Vertica's `ORDER BY` puts nulls by default, and whether it takes
  `NULLS FIRST`, was not settled from the sources here; the rows are sorted by the evaluator.
- **No foreign keys** are read: Vertica's constraint catalogue differs from PostgreSQL's, so loading
  imports no relationships from a Vertica database.

## Credentials

`source.credentials {kind: "vertica", server, user, password}` (held by the session in memory,
keyed by `host:port` with port 5433 by default), else `BICRAFT_VERTICA_USER` and
`BICRAFT_VERTICA_PASSWORD`. The user name is 1 to 128 bytes. The password is never written, logged
or returned. Privacy levels and Data source settings use the kind `vertica`.

## Tested

Against the fake server's Vertica mode only (`crates/postgres/tests/fake_pg.rs`, the
`vertica_*` tests): the startup and its parameters, each sign-in (SHA-512, Vertica's MD5 code,
PostgreSQL's MD5, cleartext inside TLS; cleartext refused without it; a wrong password), the
row description and text values (binary in escape format included), server errors, the options,
an endless answer to a description stopped at the cap and a slow answer stopped by the command
timeout; the parser of Vertica's messages is in the fuzz smoke test and the `pg_messages` fuzz
target. In the engine (`crates/engine/tests/model/postgres_tests.rs`) Get data to refresh,
credentials, privacy level and Data source settings; DirectQuery's grouped query equal to the
rows' answer (`direct_query_fold_tests.rs`); the Get data entry in English and French
(`crates/ui/src/tests/get_data_ui_tests.rs`).

## Not done

- A real Vertica server: the startup, the row description, the SHA-512 answer and the catalogue
  query are from the sources above, never checked against one.
- Complex types, intervals, `TIMETZ`; the binary transfer format; prepared statements.
- Sort folding, foreign keys, native queries.
- Kerberos, OAuth and Vertica's other sign-in methods; the server's load balancing
  (`connection_load_balance`) and backup hosts.
- The Navigator's M compared with Desktop's for this connector.
