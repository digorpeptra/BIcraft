# Data Virtuality LDW connector (PostgreSQL's protocol, as implemented in `crates/postgres`)

Status: implemented 2026-12-17 (G21), **not yet tried against a real Data Virtuality server**: no
server was available, so the connector is written from the public documentation below and tested
against the scripted PostgreSQL server of `crates/postgres/src/fake.rs` only.
`DataVirtuality.Database(server, database [, options])` in BIcraft's Power Query evaluator, over
PostgreSQL's frontend/backend protocol (version 3), encrypted with TLS unless the caller turns that
off, signing in with a user name and password. It is a mode of the PostgreSQL connector's client
(`PostgresConnector::data_virtuality`), with credentials of its own. Opt-in like the other database
connectors ([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["datavirtuality"]`. Get data's *Data Virtuality LDW* entry (2026-12-17, G58)
takes the server and the database as Learn's dialog shows them and a user name and password, sent
by `source.credentials {kind: datavirtuality}` only when typed (the password emptied once sent,
never in the command history), then `source.navigate {kind: datavirtuality, server, database}`;
no SQL statement.

**Sources** (read 2026-12-17). Microsoft Learn's page `power-query/connectors/data-virtuality-ldw`
(general availability; Power BI semantic models and Power Query Online; Basic authentication only;
data source kind `DataVirtuality`; the function `DataVirtuality.Database`; `server` "Data
Virtuality LDW server address. You can also enter a port number", port 35433 when omitted, samples
`myServer.com:35433`; `database` the virtual database (vdb), samples `datavirtuality`,
`myCustomVdb`; an optional `options` record the page does not describe; Import and DirectQuery; no
driver, encryption, Navigator or native query named). Data Virtuality's (now CData Virtuality's)
public documentation at `docs.datavirtuality.com`: *Python* (v3 and v4: psycopg2 "uses the
PostgreSQL protocol" and can be used against the server, whose example connects with
`dbname=datavirtuality … port=35433 sslmode=require`), *Network configuration* (v3 and v4: the
server's socket bindings `dv-odbc` 35432 and `dv-odbc-ssl` 35433, the latter's transport declared
`protocol="pg"`, JDBC on 31000 and 31001), *Power BI* (v3: the connector tries SSL first and offers
to connect without it, Data source settings › Encryption changes that; the Navigator goes through
"data source and virtual" schemas to their tables and views), *Information schema* (v4: the
read-only views `information_schema.tables`, `.columns` and `.views`; `tables` has
`table_catalog`, `table_schema`, `table_name` and `table_type`, the type `SYSTEM BASE TABLE`,
`BASE TABLE`, `SYSTEM VIEW` or `VIEW`; visibility follows the user's permissions), *System
tables* and *Table metadata* (v4, v24: `SYS.Tables` and `SYS.Schemas`), *LIMIT clause* (v4:
`LIMIT [offset,] limit`, or `OFFSET … ROWS FETCH NEXT … ROWS ONLY`) and *SQL Support* (v4: "nearly
all of the functionality of SQL-92" DML). No source code was read; no Desktop run (Desktop's
connector needs Data Virtuality's ODBC driver, not installed).

## The function

`DataVirtuality.Database(server, database [, options])`: `server` is `host` or `host:port` (port
35433 by default, the server's encrypted PostgreSQL-protocol port; an IPv6 address in brackets),
`database` a virtual database name of 1 to 128 bytes (BIcraft's bound: the documentation names
none). `options` may be `null` or a record without fields: Learn documents none of its fields, so
any field is refused with an error naming it. `Value.NativeQuery` on a Data Virtuality source is
refused (Learn documents no native query).

## Navigation

The Navigator goes by schema, then table or view, as Data Virtuality's Power BI page describes. The
source is a table of the virtual database's schemas (`Name`, `Kind = "Schema"`, `Data`), each a
table of its tables and views (`Name`, `Kind = "Table"` or `"View"`, `Data`). BIcraft's Navigator
writes:

```
let
    Source = DataVirtuality.Database("host", "datavirtuality"),
    views_Schema = Source{[Name="views",Kind="Schema"]}[Data],
    orders_Table = views_Schema{[Name="orders",Kind="Table"]}[Data]
in
    orders_Table
```

The step names and keys are BIcraft's own (as for Vertica); the M Desktop's Navigator writes for
this connector has not been observed. The listing is one statement over the documented
`information_schema.tables`, the types `BASE TABLE` and `VIEW` only (the system tables and views
left out), ordered by schema and name:

```
SELECT table_schema, table_name, table_type FROM information_schema.tables
WHERE table_type IN ('BASE TABLE', 'VIEW') ORDER BY 1, 2
```

## Connection

The PostgreSQL connector's TCP and TLS path (the `SSLRequest`, then rustls; the settings and CA
file of `BICRAFT_POSTGRESQL_CA_FILE`, `BICRAFT_POSTGRESQL_TRUST_SERVER_CERTIFICATE` and
`BICRAFT_POSTGRESQL_ENCRYPT`), the same sign-ins (cleartext inside TLS only, MD5, SCRAM-SHA-256),
bounded reads, sign-in deadline and command timeout, and the session's pool of idle connections.
Data Virtuality's Power BI connector falls back to an unencrypted connection when TLS fails;
BIcraft never does on its own: TLS off is the caller's setting (`BICRAFT_POSTGRESQL_ENCRYPT=0`,
then the server's unencrypted port, 35432 by default, must be named). What differs from
PostgreSQL:

| | PostgreSQL | Data Virtuality (as sent by BIcraft) |
|---|---|---|
| Startup parameters | `user`, `database`, `client_encoding`, `DateStyle`, `bytea_output`, `extra_float_digits`, `application_name` | `user`, `database`, `client_encoding = UTF8` only: the server emulates PostgreSQL, and which settings it accepts is not documented |
| Statements | extended query (binary results) | simple queries only, results in text (the way psycopg2, the documented client, talks to it) |
| Columns of a table | `Describe` of the prepared statement | `SELECT * FROM t LIMIT 0` as a simple query, its row description |
| Catalogue | `pg_catalog` | `information_schema.tables` (above) |
| Foreign keys | `pg_constraint` | none read |

## Folding

The server runs its own SQL, "nearly all of SQL-92" DML, not PostgreSQL's. BIcraft folds only
what the documentation settles:

- the columns kept (`SELECT "a", "b" FROM "schema"."table"`, identifiers double-quoted as SQL-92
  delimits them);
- row filters on numbers, logicals, dates (`CAST('yyyy-mm-dd' AS DATE)`, SQL-92's cast; no
  `make_date`) and nulls;
- the row limit (`LIMIT n`, documented).

Kept in the evaluator, the rows read first:

- every filter that compares text: the collation the server compares and orders text under is
  not documented (it may differ by data source), so a text comparison could keep other rows than
  M's ordinal one;
- sorts (where nulls sort and the text order are not documented), groupings (their keys may be
  text), joins (their keys may be text);
- DirectQuery reads the rows the same way: no grouped query is sent.

## Types

The row description carries PostgreSQL type ids, read as the PostgreSQL connector reads them in
text format ([data-sources.md](data-sources.md), *PostgreSQL*). Which ids the server's emulation
sends for its own types (`string`, `bigdecimal`, `clob`, …) is not documented.

## Not done

- A run against a real Data Virtuality (or CData Virtuality) server, and Desktop's Navigator M.
- The options record's fields, if Data Virtuality's connector reads any.
