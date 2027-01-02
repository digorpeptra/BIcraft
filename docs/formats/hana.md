# SAP HANA connector (SQL Command Network Protocol, as implemented in `crates/hana`)

Status: implemented 2026-12-13 (G21), **not yet tried against a real SAP HANA server**: no HANA
server was available, so the protocol is implemented from SAP's public reference and tested
against a scripted server of our own (`crates/hana/src/fake.rs`) only. `SapHana.Database(server
[, options])` in BIcraft's Power Query evaluator, over HANA's SQL Command Network Protocol on TCP,
encrypted with TLS unless the caller turns that off, signing in with a user name and password
(SCRAM). Opt-in like the other database connectors ([data-sources.md](data-sources.md),
*Connectors*): it runs only for `allow_connectors: ["saphana"]` (CLI `--allow-connector saphana`).

**Sources.** SAP's public *SAP HANA SQL Command Network Protocol Reference* (SAP HANA Platform
2.0 SPS 03, document version 1.1, 2018-10-31, published on help.sap.com): the initialization
request, message, segment and part headers, message types, part kinds, function codes, the
authentication sequence (`SCRAMSHA256`, `SCRAMPBKDF2SHA256`), connect options, the result-set
metadata, the type codes and their value encodings, the error part. SAP's *SAP HANA SQL
Reference* for the SQL written (double-quoted identifiers, `LIMIT`, `DATE'…'` literals,
`NULLS FIRST`/`NULLS LAST`, the catalog views `SYS.TABLES` and `SYS.VIEWS`). Microsoft Learn's
pages `powerquery-m/saphana-database` (the function and its options record) and
`power-query/connectors/sap-hana/overview` (server text `host:port`, port 30015 for a single
container, Implementation `"2.0"`, native queries, DirectQuery). The reference PDF could not be
downloaded again while this change was written (help.sap.com served only its script shell to the
tools used; tried again on 2026-12-13 through a plain fetch of the Help Portal page and the PDF
URLs, with the same result), so the byte layouts below are written from the reference as known
and must be checked against the document before the first connection to a real server. SAP's
own Apache-2.0 client for Node.js, [node-hdb](https://github.com/SAP/node-hdb) at commit
`5a54d908` (`lib/protocol/auth/SCRAMSHA256.js`, `lib/protocol/data/Fields.js`), was read on
2026-12-13 for three facts the reference could not be checked for: the server's proof in the
connect reply, the byte order of the client proof's field count and the field length
indicators (marked *node-hdb* below; facts only, no code copied, `THIRD_PARTY_NOTICES.md`). No
GPL source (protocol dissectors, other clients) was read; no code was ported.

## The function

`SapHana.Database(server [, options])`:

- **Server**: `host:port` (also `host`, `[v6]:port`); port 30015 by default (a single-container
  system's SQL port; a tenant database or HANA Cloud names its own, 443 for HANA Cloud).
  Credentials and privacy levels key it as `host:port` in lower case.
- **Options** (names from the M reference):

| Option | BIcraft |
|---|---|
| `Query` | the native statement, run as written; nothing folds into it |
| `Implementation` | `"2.0"` or null; anything else is refused |
| `CommandTimeout` | the longest wait for an answer (default 10 minutes) |
| `ConnectionTimeout` | the longest wait for the connection (default 15 s) |
| `EnableColumnBinding` | accepted and ignored (a client-library setting; BIcraft reads rows its own way) |
| `Distribution` | accepted and ignored (BIcraft connects to the one host named) |

Any other option is refused with its name.

## Navigation

The source's table lists the tables and views the user may read outside SAP's own schemas
(`SYS`, `_SYS_*`, `SAP_*`, `UIS`, `HANA_XS_BASE`, `XSSQLCC_*`): `Name` `schema.item`, `Schema`,
`Item`, `Kind` (`Table` or `View`), read with one statement over `SYS.TABLES` and `SYS.VIEWS`.
An item is reached as `Source{[Schema="S",Item="T"]}[Data]`, as for the other database
connectors. Power BI Desktop's own SAP HANA navigation (packages, calculation views read as
cubes, the `Contents` node) is not reproduced: calculation views are reached through a native
`Query` or `Value.NativeQuery(Source, "…")` on the server's node, which runs the statement as
written (no parameters: `EXECUTEDIRECT` binds none; `EnableFolding = true` refused). Get data writes `SapHana.Database(server, [Implementation="2.0"])`, the form Learn's
examples use.

## Connection

All integers are little-endian (the client asks for that byte order).

1. **TCP, then TLS** (on by default): TLS starts as soon as the TCP connection is open, on the
   SQL port, before any protocol byte. The certificate is checked against the bundled Mozilla
   roots and `BICRAFT_SAPHANA_CA_FILE`, for the host name; `BICRAFT_SAPHANA_TRUST_SERVER_CERTIFICATE`
   skips the name and chain check (still encrypted). `BICRAFT_SAPHANA_ENCRYPT=0` connects
   without TLS, except to a `*.hanacloud.ondemand.com` host (SAP HANA Cloud takes encrypted
   connections only): there BIcraft refuses before connecting, so no credential crosses the
   network in clear.
2. **Initialization request**, 14 bytes: `FF FF FF FF`, product version 4.20 (int1, int2),
   protocol version 4.1 (int1, int2), a reserved byte, one option: endianness (`01`) = little
   (`01`). The **reply** is 8 bytes: product version (int1, int2), protocol version (int1, int2),
   2 reserved bytes.
3. **Messages**: a 32-byte message header (session id int8, packet count int4, varpart length
   uint4, varpart size uint4, number of segments int2, 10 reserved bytes), then segments. A
   segment header is 24 bytes: length int4, offset int4, number of parts int2, segment number
   int2, kind int1 (1 request, 2 reply, 5 error), then for a request message type int1, commit
   int1, command options int1 and 8 reserved bytes, for a reply a reserved byte, the function
   code int2 and 8 reserved bytes. A part header is 16 bytes: kind int1, attributes int1, argument
   count int2, big argument count int4 (used when the count is -1), buffer length int4, buffer
   size int4; its buffer follows, padded with zeros to a multiple of 8. BIcraft sends one segment
   per message and refuses a reply larger than `max_reply_bytes` (512 MiB by default) before
   reading it.
4. **Authentication** (`AUTHENTICATE`, type 65): an `AUTHENTICATION` part (kind 33) holding a
   field list: a field count int2, then each field as a length and its bytes. The length is
   one byte from 0 to 245; `F6` is followed by an int2 length, `F7` by an int4 length, `FF` by
   a big-endian int2 length; `F8` to `FE` are refused (*node-hdb*: it writes `F6` for longer
   fields, as BIcraft does, and reads all three long forms). BIcraft sends the user name, then
   `SCRAMPBKDF2SHA256` and `SCRAMSHA256`, each followed by the same 64 random bytes (the client
   challenge, from `aws-lc-rs`'s system generator). The server answers the method it picked and its
   data, a field list: the salt (16 bytes) and the server challenge (48 bytes), plus for
   `SCRAMPBKDF2SHA256` the iteration count (4 bytes, big-endian).
   - **Key**: `SCRAMSHA256`: `SHA256(HMAC(password, salt))`; `SCRAMPBKDF2SHA256`:
     `SHA256(PBKDF2-HMAC-SHA256(password, salt, iterations, 32))`.
   - **Proof**: `HMAC(SHA256(key), salt ‖ server challenge ‖ client challenge) XOR key`, 32
     bytes, sent as a one-field list whose count is written big-endian (`00 01`, then `20`
     and the 32 bytes; *node-hdb*).
   An iteration count of 0, or above 10 000 000, is refused before any work.
5. **Connect** (`CONNECT`, type 66): the `AUTHENTICATION` part (user name, the method, the
   proof), a `CLIENTID` part (kind 35, `bicraft`) and a `CONNECTOPTIONS` part (kind 42): an option
   list, each option id int1, a type code int1 and its value (int4 for type 3, a byte for 28,
   an int2 length and bytes for 29). BIcraft sends the client locale (3) `en_US` and the data
   format version (`DATAFORMATVERSION2`, 23) 4. The reply's message header carries the session id
   every later message sends. The reply's `AUTHENTICATION` part is a field list: the method's
   name, then a one-field list (count little-endian) holding the server's proof, 32 bytes. For
   `SCRAMPBKDF2SHA256` the proof is `HMAC(HMAC(salted password, salt), client challenge ‖ salt ‖
   server challenge)`, the salted password being the PBKDF2 output (*node-hdb*; the shape of
   RFC 5802's `ServerSignature`, with the salt in place of the text "Server Key"). BIcraft
   checks it before any statement: a missing or wrong proof (a server that does not know the
   password, or a connection taken over) fails the connection with the credentials error "SAP
   HANA: the server could not be authenticated (…)". For `SCRAMSHA256` SAP's own client checks
   no server proof, and neither does BIcraft: the server is then known only through TLS.
   A refused sign-in is an error segment (SQL error 10, "authentication failed"): a credentials
   error.
6. **Statements**: `EXECUTEDIRECT` (type 2, commit 1) with a `COMMAND` part (kind 3: the SQL text
   in CESU-8). The reply of a query carries `RESULTSETMETADATA` (kind 48), `RESULTSETID` (kind
   13, 8 bytes) and `RESULTSET` (kind 5: one row per argument). The result set's attributes say
   whether more rows follow: `LASTPACKET` (1) or `RESULTSETCLOSED` (16) end it; else
   `FETCHNEXT` (type 71) with the `RESULTSETID` and a `FETCHSIZE` part (kind 45, int4 1000) asks
   for more, and a result set not closed by the server is closed with `CLOSERESULTSET` (type
   69). The connection ends with `DISCONNECT` (type 77).
7. **Errors**: an error segment (kind 5) holds an `ERROR` part (kind 6), one error per argument:
   code int4, position int4, text length int4, level int1 (0 warning, 1 error, 2 fatal), SQL
   state (5 bytes), the text, padded to a multiple of 8. A query error becomes the M error
   `DataSource.Error` "SAP HANA: SQL error 259 (HY000): invalid table name: …"; warnings are
   ignored.

A statement, its fetches and its close must finish within `CommandTimeout`, however slowly the
server sends (one byte within each read timeout still stops there); the sign-in within the connect
and command timeouts. A table's description (`SELECT * FROM t LIMIT 0`) takes no row: a server
that answers it with rows is refused at the first one ([checks.md](../dev/checks.md#servers-that-never-stop)).

### Result-set metadata

One 24-byte descriptor per column: options int1 (bit 2: nullable), type code int1, fraction
(scale) int2, length int2, a reserved int2, then four offsets uint4 (table, schema, column and
display names; `FFFFFFFF`: none) into the name area that follows the descriptors, where each
name is a length byte and CESU-8 bytes. The column is named by its display name (the alias).

## Types

| HANA type (code) | M type | Value on the wire |
|---|---|---|
| TINYINT (1) | Int16 | a null indicator byte (0: null), then 1 unsigned byte |
| SMALLINT (2) | Int16 | indicator, int2 |
| INTEGER (3) | Int32 | indicator, int4 |
| BIGINT (4) | Int64 | indicator, int8 |
| DECIMAL (5), SMALLDECIMAL (47) | Decimal | 16 bytes, IEEE 754 decimal128 in binary integer form (113-bit coefficient, 14-bit exponent biased by 6176, sign bit); byte 15 with bits `0x70` all set is null. An exponent field above 12 287 (decimal128's largest, 6111) is refused; an exponent beyond ±64 is written `digitsE±n`, so a value never becomes thousands of digits |
| REAL (6) | Single | 4 bytes IEEE; `FFFFFFFF` is null |
| DOUBLE (7) | Double | 8 bytes IEEE; all `FF` is null |
| CHAR, VARCHAR, NCHAR, NVARCHAR, STRING, NSTRING, SHORTTEXT, ALPHANUM (8–11, 29, 30, 52, 55) | Text | a length indicator (0–245 the length; 246: int2 length follows; 247: int4 length follows; 255: null), then CESU-8 |
| BINARY, VARBINARY, BSTRING (12, 13, 33) | Binary | the same length indicator, then bytes |
| DATE (14) | Date | year int2 (bit 15 set when not null), month int1 (0–11), day int1 |
| TIME (15) | Time | hour int1 (bit 7 set when not null), minute int1, milliseconds int2 |
| TIMESTAMP (16) | DateTime | DATE then TIME |
| LONGDATE (61) | DateTime | int8: 100-ns ticks since 0001-01-01 plus 1; 3155380704000000001 is null |
| SECONDDATE (62) | DateTime | int8: seconds since 0001-01-01 plus 1; 315538070401 is null |
| DAYDATE (63) | Date | int4: days since 0001-01-01 plus 1; 3652062 is null |
| SECONDTIME (64) | Time | int4: seconds since midnight plus 1; 86402 is null |
| BOOLEAN (28) | Logical | one byte: 0 false, 1 null, 2 true |

**Large objects** (CLOB 25, NCLOB 26, BLOB 27, TEXT 51, BINTEXT 53; 2027-01-01). A row holds a descriptor: source type (1 bytes, 2 single-byte
text, 3 CESU-8 text), options (1 null, and nothing follows; 2 data included; 4 last data), two bytes unused, the length in characters and in
bytes (int8 each), an 8-byte locator, the length of the first piece (int4) and that piece. The rest is asked for with `READLOB` (message type 16; part 17: locator,
position from 1, length int4, 4 bytes unused), 262,144 at a time; the answer's part 18 has the locator, the options, the piece's length
(int4), 3 bytes unused and the piece. Positions count bytes, or UTF-16 units for source type 3. One past the largest value (256 MiB) is refused before it is read.
Facts from node-hdb 2.31.1 (`lib/protocol/Reader.js`, `Lob.js`, `data/ReadLobRequest.js`, `data/ReadLobReply.js`); **not seen on a real server**.

Locators (31 and 32) and spatial
values (ST_GEOMETRY 74, ST_POINT 75) are refused with a message naming the column: "SAP HANA:
column `X` is a spatial value (ST_POINT), which BIcraft does not read yet". Other codes (FIXED8,
FIXED12, FIXED16, ABAP types) are refused the same way. Since 2026-12-23 a table is
described with them: a load leaves `BLOB` and the spatial columns out
([data-sources.md](data-sources.md#binary-columns)), and a query that removes the others runs. Integers, `DOUBLE`, `DECIMAL`, `DATE`,
`DAYDATE` and `BOOLEAN` columns compare as M does (folded filters, sorts and groups); text,
`REAL`, times and timestamps do not.

## SQL and folding

`crates/hana/src/sql.rs`, from the SAP HANA SQL Reference: identifiers in double quotes (`"`
doubled), text constants `'…'` (`'` doubled), dates `DATE'yyyy-mm-dd'`, `TRUE`/`FALSE`, a row
limit `LIMIT n` (no rows: an outer `WHERE 1 = 0`), sorts `ASC NULLS FIRST` / `DESC NULLS LAST`
(M's order), left joins of subqueries, `GROUP BY` with `SUM`, `MIN`, `MAX`, `COUNT`; sums of
small integers are cast to `BIGINT`, a row expression computes in `BIGINT`, `DOUBLE` or exact
decimals as the other dialects do. DirectQuery visuals send the same grouped query (G141).

## Credentials

`source.credentials {kind: saphana, server, user, password}` keeps them in memory for the
session; else `BICRAFT_SAPHANA_USER` / `BICRAFT_SAPHANA_PASSWORD`. Never written, logged or
returned; the password's `Debug` is hidden.

## Tested

Against the fake server only (`crates/hana/tests/fake_hana.rs`, `crates/hana/tests/fuzz_smoke.rs`
and the cargo-fuzz target `hana_replies`, [checks.md](../dev/checks.md#fuzzing),
`crates/engine/tests/model/hana_tests.rs`, the `hana` module of
`crates/engine/src/direct_query_fold_tests.rs`): the handshake and both SCRAM methods (the fake
computes the proof from the password it holds and refuses a wrong one; it sends its own proof,
and a wrong or missing one stops the connection before any statement), every mapped type with
nulls, rows over several fetches, an SQL error, large objects by pieces, TLS with the fake's test CA, the
plain connection, the refusal of an unencrypted HANA Cloud host, `Value.NativeQuery`, Get data's
M, preview, load and refresh (also Get data's SAP HANA database entry,
`crates/ui/src/tests/get_data_ui_tests.rs`), and a DirectQuery visual's grouped query equal to
the row path. The fake implements the
protocol from this note, so a misreading of the reference would be shared by both sides: only a
real server can settle it.

## Not done

- Not tried against a real HANA server; byte layouts to be checked against SAP's reference.
- Desktop's navigation of packages and calculation views (cubes), `Cube.*` steps.
- Spatial values, FIXED types, prepared statements with parameters (`Value.NativeQuery`
  with parameters or `EnableFolding = true`), compressed packets, distributed (multi-host)
  connections, JWT/SAML/Kerberos sign-ins.
- The server's proof for `SCRAMSHA256` (SAP's own client checks none; the layout of what a
  server sends there is unknown).
- Passwords are sent through SCRAM in CESU-8, SAP's client hashes UTF-8: the two differ only for
  characters outside the Basic Multilingual Plane, and which one a real server expects is
  unchecked.
