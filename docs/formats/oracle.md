# Oracle Database connector (Oracle Net and TTC, as implemented in `crates/oracle`)

Status: implemented 2026-12-15 (G21, part 1), **not yet tried against a real Oracle Database**: no
Oracle server was available, so the protocol is implemented from the sources below and tested
against a scripted server of our own (`crates/oracle/src/fake.rs`) only. `Oracle.Database(server
[, options])` in BIcraft's Power Query evaluator, over Oracle Net (TNS packets) and the two-task
protocol (TTC) on TCP, or TLS for a `tcps://` server, signing in with a user name and password
(O5LOGON). Opt-in like the other database connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["oracle"]` (CLI `--allow-connector oracle`).

**Sources.** Oracle's open-source driver python-oracledb (dual-licensed UPL-1.0 or Apache-2.0),
its thin-mode sources under `src/oracledb/impl/thin/` at commit `91355e451d771dc6783a477256fe2a69be6dbd51`,
read for the protocol's facts: packet layouts, message and function codes, capability bytes, the
O5LOGON key derivations, the TTC field versions and the value encodings. The table of data types
sent at sign-in (`crates/oracle/src/proto.rs`, `DATA_TYPES`) is generated from that commit's
`data_types.pyx`: constants only, credited in the file and in `THIRD_PARTY_NOTICES.md`; no code
was ported. Microsoft Learn's pages `powerquery-m/oracle-database` (the function and its options
record) and `power-query/connectors/oracle-database` (server forms, native queries, hierarchical
navigation). Oracle's *SQL Language Reference* for the SQL written and *Database Reference* for
the catalog views `ALL_TABLES`, `ALL_VIEWS` and `ALL_USERS`. No GPL source was read and no other
Oracle client library was used.

## The function

`Oracle.Database(server [, options])`:

- **Server** (Easy Connect): `host`, `host:port`, `host/service`, `host:port/service`,
  `[v6]:port/service`, each optionally after `tcp://` or `tcps://` (TLS); port 1521 by default;
  no service: the listener's default. Credentials and privacy levels key it as
  `host:port[/service]` in lower case. Refused with their reason: connect descriptors
  (`(DESCRIPTION=…)`), the `host:port:SID` form, Easy Connect parameters (`?…`), server types
  and instance names (`/service:dedicated`, `/service/instance`). A bare name is a host name:
  BIcraft reads no `tnsnames.ora` and resolves no alias.
- **Options** (names from the M reference):

| Option | BIcraft |
|---|---|
| `Query` | the native statement, run as written; nothing folds into it |
| `CommandTimeout` | the longest wait for an answer (default 10 minutes) |
| `ConnectionTimeout` | the longest wait for the connection (default 15 s) |
| `HierarchicalNavigation` | `true`: schemas first, then their tables and views |
| `CreateNavigationProperties` | accepted and ignored (BIcraft makes no relationship columns) |

Any other option is refused with its name.

## Navigation

Flat (the default): the tables and views the user may read outside the schemas Oracle maintains,
`Name` `SCHEMA.TABLE`, `Schema`, `Item`, `Kind` (`Table` or `View`), read with one statement:
`ALL_TABLES` (not dropped, not nested, not secondary) `UNION ALL` `ALL_VIEWS`, owners in
`ALL_USERS` with `ORACLE_MAINTAINED = 'N'`, ordered by owner and name. An item is reached as
`Source{[Schema="S",Item="T"]}[Data]`. With `HierarchicalNavigation = true` the source's table
lists schemas (`Kind` `Schema`), each one's `Data` its tables and views (`Name` the table's). A
table's columns are read with `SELECT * FROM "S"."T" WHERE 1 = 0`. `Value.NativeQuery(Source,
"…")` on the server's node runs the statement as written (no parameters, `EnableFolding = true`
refused). Get data writes `Oracle.Database(server)`, or `Oracle.Database(server, [Query="…"])`.

## Connection

1. **TCP, or TLS for `tcps://`**: TLS starts as soon as the TCP connection is open. The
   certificate is checked against the bundled Mozilla roots and `BICRAFT_ORACLE_CA_FILE`, for the
   host name; `BICRAFT_ORACLE_TRUST_SERVER_CERTIFICATE` skips the name and chain check (still
   encrypted). A plain `tcp` server sends the password only as O5LOGON's encrypted form, but the
   rows in clear: Oracle's own network encryption (not TLS) is not negotiated.
2. **TNS packets**: an 8-byte header (length, checksum, type, flags, header checksum), the length
   on 2 bytes until the listener accepts, on 4 bytes after when the accepted version is 315 or
   more. `CONNECT` (1) carries the connect data (`(DESCRIPTION=(CONNECT_DATA=(SERVICE_NAME=…)(CID=
   (PROGRAM=bicraft)(HOST=bicraft)(USER=bicraft)))(ADDRESS=(PROTOCOL=tcp|tcps)(HOST=…)(PORT=…)))`,
   generic identifiers so that nothing about the user's machine is sent) inline up to 230 bytes,
   else in a following `DATA` packet. The listener answers `ACCEPT` (2: version, SDU, flags),
   `REFUSE` (4: the reason, shown as "Oracle: the listener refused the connection (ORA-12514)"),
   `REDIRECT` (5: another address, followed at most 8 times) or `RESEND` (11: the same request
   again; over TLS after a new handshake when its flags ask for one). A server that asks for
   Oracle's native network encryption or checksums is refused by name.
3. **TTC messages** in `DATA` packets (2 bytes of data flags, then messages): the protocol
   message (driver name `BIcraft`), the data types message (the capability bytes and the table
   above), then functions: a header (3, the function code, a sequence number, and at field
   version 18 or later an 8-byte token) and its fields in TTC's variable-length integers and
   chunked byte strings. BIcraft announces field version 24 and uses the lower of that and the
   server's; servers below 8 (before 12.2) are refused. Each answer ends at a `STATUS` (9) or
   `ERROR` (4) message. A `MARKER` packet from the server (a break) is answered with a reset
   marker, the packets up to the server's reset are dropped, and the error that follows is read.
4. **Sign-in, O5LOGON** (`AUTH` phase one, function 118, with the user name; phase two, 115):
   the server sends `AUTH_VFR_DATA` (the salt, and the verifier type in its flags: 0x4815 for
   12c, 0xB152 or 0x1B25 for 11g; any other is refused by name), `AUTH_SESSKEY` and for 12c
   `AUTH_PBKDF2_CSK_SALT`, `AUTH_PBKDF2_VGEN_COUNT`, `AUTH_PBKDF2_SDER_COUNT`.
   - **12c**: password key `PBKDF2-HMAC-SHA512(password, salt ‖ "AUTH_PBKDF2_SPEEDY_KEY",
     vgen count, 64)`; password hash `SHA512(key ‖ salt)`, its first 32 bytes the AES-256 key.
   - **11g**: password hash `SHA1(password ‖ salt)` and 4 zero bytes, the AES-192 key.
   - The server's session key is decrypted (AES-CBC, zero IV, no padding), the client's own random
     key of the same length encrypted and sent as `AUTH_SESSKEY`; the combo key is derived from
     both (12c: `PBKDF2-HMAC-SHA512` over the upper-case hex of the two halves, with the CSK salt and
     the sder count, 32 bytes; 11g: the two `MD5`s of bytes 16 to 40 of the halves, XORed); the password is sent as `AUTH_PASSWORD`, 16 random bytes
     then the password, encrypted with the combo key; for 12c also `AUTH_PBKDF2_SPEEDY_KEY`.
   - Phase two's answer carries `AUTH_SVR_RESPONSE`: decrypted with the combo key, bytes 16 to
     31 must read `SERVER_TO_CLIENT`. BIcraft checks it before any statement: a missing or wrong
     proof (a server that does not know the password) fails the connection with a credentials
     error. A refused sign-in (ORA-01017, ORA-01005, ORA-28000 locked, ORA-28001 expired,
     ORA-01045) is a credentials error; the password never appears in an error.
   - `AUTH_ALTER_SESSION` sets the session's time zone to `+00:00`, so local timestamps are read
     as written.
5. **Statements**: `EXECUTE` (function 94) parses, executes and fetches the first 500 rows of a
   `SELECT` in one round trip; `FETCH` (5) asks for 500 more until the server's error 1403 (no
   more rows). A finished cursor is closed with the next call (a piggybacked close, 17/105). The
   reply's `DESCRIBE_INFO` gives each column's type, precision, scale, size, character set form
   and name; `ROW_HEADER` and `BIT_VECTOR` say which values of a row repeat the previous row's
   (not sent again); `ROW_DATA` holds the others. A server error becomes the M error
   `DataSource.Error` "Oracle: ORA-00942: table or view does not exist". A statement, its
   fetches and its sign-in must finish within the connect and command timeouts however slowly
   the server sends; a value larger than 256 MiB is refused before it is read.

## Types

| Oracle type (number) | M type | Value on the wire |
|---|---|---|
| NUMBER, FLOAT, INTEGER (2), BINARY_INTEGER (3) | Decimal (exact text) | an exponent byte, then base-100 digits (negatives complemented, ending with 102) |
| BINARY_DOUBLE (101) | Double | 8 bytes IEEE, sign bit flipped (negatives: all bits) |
| BINARY_FLOAT (100) | Single | 4 bytes, the same way |
| VARCHAR2, NVARCHAR2 (1), CHAR, NCHAR (96), LONG (8) | Text | the database character set (UTF-8) or, for N types, the national one (AL16UTF16 or UTF8) |
| RAW (23), LONG RAW (24) | Binary | bytes |
| DATE (12), TIMESTAMP (180), TIMESTAMP WITH LOCAL TIME ZONE (231) | DateTime | century+100, year+100, month, day, hour+1, minute+1, second+1, then nanoseconds (4 bytes) |
| TIMESTAMP WITH TIME ZONE (181) | DateTimeZone | the UTC time as above, then the offset hours+20 and minutes+60; a region name (bit 0x80) is refused |
| BOOLEAN (252) | Logical | 23ai: `01` true, `00` false |

**Large objects** (CLOB and NCLOB, 112; BLOB, 113; 2027-01-01) are read as LONG and LONG RAW values, whole in their rows. The
first execution only describes the columns: no row comes with it. A second one of the same cursor, with the define option (0x10) and no text, gives
the type each column is to be sent in (type, flag 1, size 0x7FFFFFFF for these, character set, form); the rows then come by fetches.
An empty one is null, as an empty text is in Oracle. Facts from python-oracledb 26.2.0 (`impl/thin/messages/base.pyx` and `execute.pyx`), what it does for
`fetch_lobs = False`; **not seen on a real server**: `crates/oracle/tests/fake_oracle/real_server.rs` has the question, for G1307.

Refused with the column's name ("Oracle: column `DOC` is a file locator (BFILE), which
BIcraft does not read yet"): BFILE, JSON, VECTOR, object types and XMLTYPE,
cursors, ROWID and UROWID, INTERVAL YEAR TO MONTH and INTERVAL DAY TO SECOND, and any other type
number. Numbers, `BINARY_DOUBLE` and dates compare as M does (folded filters and sorts); text
does not (the session's linguistic sort is unknown to BIcraft), nor `BINARY_FLOAT`.

## SQL and folding

`crates/oracle/src/sql.rs`, from Oracle's SQL Language Reference: identifiers in double quotes
(`"` doubled), text constants `'…'` (`'` doubled; an empty text is refused, since Oracle reads
`''` as null), dates `DATE 'yyyy-mm-dd'`, a row limit `FETCH FIRST n ROWS ONLY` (no rows: an
outer `WHERE 1 = 0`), sorts `ASC NULLS FIRST` / `DESC NULLS LAST` (M's order). `NaN` is over every
number there and over none for M: `>` and `>=` on a `BINARY_DOUBLE` add `c IS NOT NAN`. Column selection,
row filters, sorts and row limits fold; logical constants, grouping and joins do not (the step
runs in BIcraft).

## Credentials

`source.credentials {kind: oracle, server, user, password}` keeps them in memory for the
session; else `BICRAFT_ORACLE_USER` / `BICRAFT_ORACLE_PASSWORD`. Never written, logged or
returned; the password's `Debug` is hidden.

## Not done yet

`tnsnames.ora` aliases and connect descriptors, wallets, Kerberos and Windows authentication,
Oracle's native network encryption, intervals, ROWIDs, objects, JSON and vectors, time
zones given by region name, folding of groups and joins, the Get data gallery entry, and a check
against a real server ([gaps-open.md](../gaps-open.md), G21).

## Tested

Against the fake server only (`crates/oracle/tests/fake_oracle.rs`,
`crates/oracle/tests/fuzz_smoke.rs`, `crates/engine/tests/model/oracle_tests.rs`): both
verifiers (the fake checks the password and refuses a wrong one with ORA-01017; it proves the
session key, and a wrong proof stops the connection before any statement), an unknown verifier
refused, the listener's refusal and redirect, TLS with the fake's test CA, every mapped type with
nulls at field versions 8, 13 and 24 with repeated values sent as bit vectors and both national
character sets, rows over several fetches with their cursors closed, server errors with and
without a break marker, large objects over several fetches, intervals refused, navigation flat and by schema, the folded
`SELECT`, `Value.NativeQuery`, and Get data's M, preview, load and refresh in the engine.
