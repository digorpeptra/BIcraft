# Access databases (`Access.Database`, `crates/access`)

Status (G108, 2026-12-13, third lot): `Access.Database` runs over `bicraft-access`, BIcraft's
reader of the Jet 4 (`.mdb`, Access 2000 to 2003) and ACE (`.accdb`, Access 2007 and later)
formats described below. It reads the user tables, each when its `Data` is first used, and runs
the simple saved queries (one table, or two joined on equal columns, with a column list, `WHERE`,
`ORDER BY`, `DISTINCT` and `TOP`); any other saved query is an error saying why, with its SQL
rebuilt from `MSysQueries` (*Saved queries* below). Get data has an *Access database* entry
(`source.navigate {kind: access}`, *Get data* below) and a refresh reads the file again. Nothing
here has been compared with Desktop (no Desktop round opened an Access file); the saved queries'
rows are compared with the rows the Access database engine itself gave for them.

**Sources.** Microsoft Learn: the `Access.Database` function page (its signature and the two
options `CreateNavigationProperties` and `NavigationPropertyNameGenerator`; the page describes
no result shape) and the *Access database* connector page (import only; its Navigator lets one
"select the database information you want"; the page, updated 2026-12-02, shows no M code). The
`MSysQueries` codes under *Saved queries* come from Jackcess's `impl/query/QueryImpl.java`,
`impl/query/QueryFormat.java`, `impl/query/BaseSelectQueryImpl.java` and `query/Query.java` at the
same commit. Access SQL's meaning comes from Microsoft Learn's Access SQL reference: *ALL,
DISTINCT, DISTINCTROW, TOP predicates* (`TOP` does not choose between equal values; `DISTINCTROW`
is ignored when a query reads one table), *Like operator* and *Retrieve records using Access SQL*
(the wildcards `*`, `?`, `#`, `[…]`, `[!…]`), *Comparison of Microsoft Access SQL and ANSI SQL*
(`%` and `_` are wildcards through the ACE OLE DB provider, literals through DAO), *ORDER BY
clause* (ascending by default; Memo and OLE Object fields are not sorted) and *INNER JOIN* and
*LEFT JOIN, RIGHT JOIN operations* (which side keeps all its records; joining Memo or OLE Object
fields is an error; both updated 2022-08-17). The file layout was learnt by reading Jackcess (Apache-2.0,
github.com/jahlborn/jackcess, commit be0a2139b087a227d14cafd4ea231306a5a3a862), files
`impl/JetFormat.java`, `impl/PageChannel.java`, `impl/DefaultCodecProvider.java`,
`impl/DatabaseImpl.java`, `impl/TableImpl.java`, `impl/UsageMap.java`, `impl/ColumnImpl.java`,
`impl/LongValueColumnImpl.java`, `impl/NullMask.java` and `DataType.java`; no code was ported,
the only values taken over are interoperability constants (offsets, flags, type codes, the
header mask). Black-box observation: the fixtures of `crates/access/tests/data`, which
`oracles/access-fixtures/make-fixtures.ps1` created with the Access database engine of Microsoft
Access 16.0.20625.20206 (Microsoft 365) through DAO and the ACE OLE DB provider, on synthetic
rows; the reader's results are compared with the rows the script inserted (`items.tsv`) and,
for the saved queries, with the rows the engine gave the script through DAO (`queries.tsv`).
mdbtools (GPL/LGPL) was not read.

## Header (page 0)

| Offset | Size | Meaning |
|---|---|---|
| 0 | 4 | `00 01 00 00` |
| 4 | 15 | `Standard Jet DB` (Jet 4) or `Standard ACE DB` (ACE); `MSISAM Database` is refused |
| 20 | 1 | Version: 0 Jet 3 (refused: 2 KB pages), 1 Jet 4, 2 ACE 2007, 3 ACE 2010, 5 ACE 2016, 6 ACE 2019 |
| 24 | 128 | Masked: XORed with a fixed 128-byte mask (`header.rs`) |
| 62 | 4 | (masked) Encoding key: zero unless the pages are encrypted |
| 66 | 40 | (masked) Database password, masked again with the 4 bytes of the creation date's whole days |
| 114 | 8 | (masked) Creation date, a double |

A non-zero encoding key or password refuses the file: *the database is encrypted* or *is
protected by a password*. Observed: Jet 4 with the engine's encryption (`dbEncrypt`) and ACE with
a password both have a non-zero key (the ACE file was also written as version 3). The fixtures
keep only the first page of those two files: the reader refuses them from the header alone.

## Pages

Pages are 4096 bytes; page *n* starts at *n* × 4096. Byte 0 is the type: 1 data, 2 table
definition, 3 and 4 index, 5 usage map. Page numbers read from the file must be below the file's
page count; a chain of pages longer than that count is broken.

A data page has its row count at offset 12 (u16) and, from offset 14, one u16 location per row.
A location's low 13 bits are the row's start; a row ends where the row before it starts (row 0 at
the page's end). Bit 15 marks a deleted row, bit 14 an overflow row, whose 4 bytes are a pointer
(row number in the low byte, page in the three high bytes) to where its data is; the row pointed
to is marked deleted, and only its overflow bit counts. Bytes 4 to 7 of a data page name the
table definition it belongs to; pages of long values hold `LVAL` there instead.

## Usage maps

A table definition points (offset 55, a row pointer) to the row of its *owned pages* map:

- type 0 (inline): the first page (u32), then a bitmap, bit *i* for page first + *i*;
- type 1 (reference): u32 numbers of usage-map pages (type 5), each a bitmap from offset 4
  covering (4096 − 4) × 8 pages, the *k*-th starting at page *k* × 32,736.

The rows of a table are those of its owned data pages that name it, in page order and row order.

## Table definitions

The first page (type 2) is followed by continuation pages (u32 at offset 4), whose bytes after
their 8-byte header are appended. In the joined bytes:

| Offset | Size | Meaning |
|---|---|---|
| 45 | 2 | Column count |
| 51 | 4 | Index count (each takes 12 bytes from offset 63) |
| 55 | 4 | Owned pages map (row pointer) |
| 63 + 12 × indexes | 25 × columns | Column descriptors |
| then | | Column names: u16 byte length, UTF-16LE |

A column descriptor: type code (0), column number (5, its bit in the null mask), variable-length
index (7), precision (11) and scale (12) for decimals, flags (15: bit 0 fixed length), offset in
the fixed part (21), length (23). Columns keep the descriptors' order (the order Access shows).

## Rows

A row starts with its column count (u16) and ends with its null mask, one bit per column
(LSB first), set when the value is present. Before the mask come the variable-length column
count (u16), then their offsets from the row's start, u16 each, going back from the mask: the
offset of variable column *i* is at mask − 4 − 2*i*, and its value ends at the next one's offset.
A fixed column's value is at 2 + its fixed offset. A column numbered past the row's column
count, or a variable column past the row's count, is null (a column added after the row was
written).

## Values

| Code | Access type | Bytes | Read as | M type |
|---|---|---|---|---|
| 0x01 | Yes/No | the null mask bit itself | true or false, never null | `Logical.Type` |
| 0x02 | Byte | 1 | unsigned | `Byte.Type` |
| 0x03 | Integer | 2 LE | signed | `Int16.Type` |
| 0x04 | Long Integer, AutoNumber | 4 LE | signed | `Int32.Type` |
| 0x05 | Currency | 8 LE | signed ten-thousandths | `Currency.Type` (a decimal) |
| 0x06 | Single | 4 LE | IEEE | `Single.Type` |
| 0x07 | Double | 8 LE | IEEE | `Double.Type` |
| 0x08 | Date/Time | 8 LE double | whole days from 1899-12-30; the fraction's absolute value is the time of day, whatever the sign | `DateTime.Type` |
| 0x09 | Binary | variable | bytes | `Binary.Type` |
| 0x0A | Short Text | variable | text (below) | `Text.Type` |
| 0x0B | OLE Object | long value | not read: an error cell | `Any.Type` |
| 0x0C | Long Text (memo) | long value | text (below) | `Text.Type` |
| 0x0F | GUID | 16 | first three parts little-endian | `Text.Type`, written as `Guid.From` writes GUIDs |
| 0x10 | Decimal | 17 | a sign byte (non-zero negative), then four u32 LE words, the most significant first; the column's scale | `Decimal.Type` |
| 0x12 | Attachment, multi-value | 4 | the key of rows in a hidden table: not read, an error cell | `Any.Type` |
| 0x13 | Large Number | 8 LE | signed | `Int64.Type` |
| 0x14 | Date/Time Extended | 42 | not read: an error cell | `Any.Type` |

Text is UTF-16LE, unless it starts with `FF FE`: then a zero byte switches between one byte per
character (the character's low byte, the high byte zero) and two bytes per character, starting
with one. The M types are BIcraft's choice (the Learn pages give none), not compared with Desktop.

## Long values

A memo or OLE value in a row is a 12-byte reference: a u32 whose low 30 bits are the length,
then a row pointer, then 4 unused bytes. Its two high bits say where the bytes are: `0x80` the
reference is followed by the value in the row; `0x40` the value fills the row pointed to;
neither, a chain of rows, each starting with the pointer to the next, then a part of the value,
until the length is read. A length over the cap stops the read; a chain that ends early leaves an
error in the cell.

## Catalog

`MSysObjects` is the table defined on page 2. Its columns `Id`, `ParentId`, `Name`, `Type` and
`Flags` list every object. The container *Tables* is the row named `Tables` whose `ParentId` is
`0x0F000000`. User tables: `Type` 1 under *Tables*, without the system flags `0x80000000` and
`0x2`; their `Id` is their definition's page. Linked tables: `Type` 4 (ODBC) or 6 under
*Tables*. Saved queries: `Type` 5, except the engine's own queries, whose names start with `~`.

## Saved queries

`MSysQueries` is a system table (`Type` 1 under *Tables*, with the system flags). Its columns, as
the fixtures have them: `Attribute` (byte), `Expression` (memo), `Flag` (integer), `LvExtra`
(long), `Name1` and `Name2` (text), `ObjectId` (long: the query's `Id` in `MSysObjects`, a
negative number in the fixtures) and `Order` (binary, 4 bytes, big-endian: the row's place among
the rows of its attribute). BIcraft takes the rows of a query's `ObjectId`, ordered by `Attribute`
then `Order`.

| `Attribute` | Meaning |
|---|---|
| 0 | first row, `Flag` 0 (observed) |
| 1 | the query's type in `Flag`: 2 make-table, 3 append, 4 update, 5 delete, 6 crosstab, 7 data definition, 8 pass-through, 9 union (Jackcess); observed absent from select queries, `Flag` 5 for a `DELETE` |
| 2 | a parameter: its name in `Name1`, its type in `Flag` |
| 3 | the select options in `Flag`: 0x01 `*`, 0x02 `DISTINCT`, 0x04 owner access, 0x08 `DISTINCTROW`, 0x10 `TOP` with its count in `Name1`, 0x20 `PERCENT` (Jackcess; observed: `TOP 3` is `Flag` 16 and `Name1` "3", `DISTINCT` `Flag` 2) |
| 4 | a remote database |
| 5 | a table read: its name in `Name1`, its alias in `Name2` |
| 6 | a column: `Expression`, its alias in `Name1` |
| 7 | a join: the left table in `Name1`, the right one in `Name2` (each its alias, or its name without one), `Flag` 1 inner, 2 left, 3 right, the condition in `Expression` |
| 8 | the `WHERE` condition, in `Expression` |
| 9 | a `GROUP BY` item |
| 10 | the `HAVING` condition |
| 11 | an `ORDER BY` item: `Expression`, `Name1` "d" when descending (observed lower case) |
| 255 | last row (observed) |

Expressions are kept as the saved SQL wrote them (observed: `Big > 1000000`, single-quoted texts,
parentheses and `NOT Code IS NULL` as written). The rebuilt SQL is `SELECT [DISTINCT |
DISTINCTROW] [TOP n [PERCENT]] columns FROM tables [WHERE …] [GROUP BY …] [HAVING …] [ORDER BY
… [DESC]];`, the `FROM` part `t [AS a], …` or, with one join, `a INNER|LEFT|RIGHT JOIN b ON
condition`; on the fixtures it gives back the text the script saved. It is not rebuilt for action,
crosstab, union, pass-through and data-definition queries, queries with parameters or a remote
database, and queries with several joins (their nesting is not rebuilt).

A select query runs when it reads one table or saved query (queries nested at most 8 deep), or two
joined once:

- **Join.** The condition is equal columns, one of each table, combined with `AND`. An inner join
  keeps the pairs whose columns are equal; a left join keeps every row of the left table, a right
  join every row of the right one, the other side's columns null where nothing matches. A null
  never matches; texts match ignoring case. A Memo or OLE column, or a text compared with a
  number, is refused.
- **`WHERE`.** Column references (`C`, `T.C`, `[a name]`), number, text (`'…'`, `"…"`), date
  (`#2020-01-31#`, `#1/31/2020#`, optionally `hh:mm[:ss]`), `True`, `False` and `Null`
  constants, `=`, `<>`, `<`, `<=`, `>`, `>=`, `IS [NOT] NULL`, `[NOT] LIKE`, `[NOT] BETWEEN`,
  `AND`, `OR`, `NOT` and parentheses, with SQL's three-valued logic (a comparison with null is
  unknown; a row is kept when its condition is true). Numbers of every type compare as numbers
  (currency and decimals as doubles), yes/no as -1 and 0, dates with dates or numbers (days). Texts
  compare ignoring case; their order (`<`, `ORDER BY`) is read only when both texts hold letters,
  digits and spaces, where Access's General sort order is the characters' order ignoring case (it
  agreed on the fixture's codes); another text order is refused. `LIKE` reads Access's own
  wildcards; a pattern with `%` or `_` is refused, as the file does not say whether DAO (literals)
  or the OLE DB provider (wildcards) saved it.
- **Columns.** Each column is a column reference, named by its alias or its own name (observed:
  `i.ID` gives `ID`), typed as the column it reads; `*` gives every column. Two columns of one name
  are refused.
- **`ORDER BY`.** Columns of the tables or the query's own column names; nulls first when
  ascending (observed), ties kept in their order then broken by the next item (observed); a Memo or
  OLE column is refused.
- **`DISTINCT`** keeps the first of each set of equal rows (texts ignoring case: BIcraft's reading).
  **`TOP n`** keeps n rows and those tied with the n-th on the `ORDER BY` items; `TOP n PERCENT`
  is refused. `DISTINCTROW` is ignored on one table and refused on a join.
- Without `ORDER BY`, rows come in the table's order (a join: the kept side's order); Access
  promises no order, and the tests compare such queries as sets of rows.

Anything else (`GROUP BY`, `HAVING`, functions, arithmetic, `&`, `IN`, subqueries, unknown names)
is refused: the error reads ``the saved query `Q` is not run: <why>. Its SQL: <SQL>``. A join gives
at most the row cap's rows. `Database::query_sql` gives the rebuilt SQL alone.

## In Power Query

`Access.Database(database, options)` gives a navigation table with the columns `Name`, `Data`,
`Schema`, `Item`, `Kind`, the columns of BIcraft's other database navigation tables, so the
navigation step `Source{[Schema="",Item="T"]}[Data]` finds its row: `Schema` is empty (Access has
no schemas), `Item` the name. The user tables come first (`Kind` "Table"), then the saved queries
(`Kind` "View"), each sorted by name. That shape is BIcraft's reading; it was not compared with
Desktop.

- A table's `Data` is its rows, typed as the table above says; an OLE, attachment, multi-value or
  extended-date cell, or a memo whose chain is broken, is an error in its cell.
- A saved query's `Data` is its rows when it is simple (*Saved queries* above), typed as the
  columns it reads; another saved query's `Data` is a `DataSource.Error` naming it, saying why
  and showing its rebuilt SQL.
- A linked table's `Data` is an error: the database it points to is not opened.
- `CreateNavigationProperties` (which Desktop's queries set to true) is accepted, but BIcraft's
  tables carry no navigation properties; `NavigationPropertyNameGenerator` and any other option
  are refused.
- An encrypted or password-protected file, a Jet 3 file and a size over the evaluator's caps are
  refused; other bytes that are not an Access database are a `DataFormat.Error`.
- Only the catalog is read when the navigation table is made: each table is read the first time
  its `Data` is used (a field or item access, a library call, `try`, a comparison), once. A table
  that does not read (a broken page, more rows than the row cap) is an error where it is used,
  not when the database is listed.

Caps: rows of a table at most the evaluator's row limit, one long value at most its cell limit,
the texts of a table at most four times its byte limit.

## Get data

`source.navigate {path, kind: access}` (the kind is also taken from a `.accdb` or `.mdb`
extension) and Get data's *Access database* entry list the tables (`Table`) and saved queries
(`View`) in the navigation table's order. Each item's query is

```m
let
    Source = Access.Database(File.Contents("C:\data\shop.accdb"), [CreateNavigationProperties=true]),
    _Items = Source{[Schema="",Item="Items"]}[Data]
in
    _Items
```

the step named as BIcraft's other database Navigators name theirs (`schema_item`, here with an
empty schema). Learn's connector page shows no query, so the shape is BIcraft's, not compared
with one Desktop wrote. The columns are typed by the file: no type-detection step. Each item is
previewed when listed (its table only is read); a simple saved query's item previews its rows,
another carries its error, with why and its SQL. Load and refresh run that query like any file query (only under the data root). A
`.pbids` file connection of protocol `file` to a `.accdb` or `.mdb` file opens with the same
source call.

## Left

- **Saved queries.** Grouping (`GROUP BY`, `HAVING`, aggregates), expressions in columns and
  conditions (functions, arithmetic, `&`, `IN`, subqueries), parameters, union, crosstab and action
  queries, several joins, `TOP PERCENT`, `LIKE` patterns with `%` or `_`, and the order of texts
  beyond letters, digits and spaces (Access's General sort order) are refused, with the reason
  and the SQL where it is rebuilt.
- Navigation properties (`CreateNavigationProperties`), linked tables, OLE, attachment,
  multi-value and extended-date cells, encrypted files, as listed above.
