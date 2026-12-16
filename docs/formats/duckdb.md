# DuckDB database files (as a data source)

| | |
|---|---|
| Used for | Users' own DuckDB database files in Get data (issue #30), read through `Odbc.DataSource` and `Odbc.Query` when the connection string names DuckDB's ODBC driver ([As a data source](#as-a-data-source)) |
| Crate | `bicraft-duckdb` (layer L0, no workspace dependencies) |
| Sources | DuckDB's own source code, MIT licence, release v1.5.6 (commit `069cc9f9b5be802405797faecc284961b07c70ef` of `duckdb/duckdb`), read as documentation of the file format: `src/storage/storage_info.cpp` and `src/include/duckdb/storage/storage_info.hpp` (headers, storage versions), `src/storage/single_file_block_manager.cpp` (database headers, blocks, checksums), `src/storage/metadata/metadata_reader.cpp` (metadata blocks), `src/common/serializer/binary_serializer.cpp` and `binary_deserializer.cpp` (field encoding), `src/storage/serialization/serialize_*.cpp` (the catalog, types, statistics and table data), `src/storage/checkpoint_manager.cpp`, `src/storage/table/row_group.cpp`, `column_data.cpp`, `row_version_manager.cpp`, `src/storage/data_pointer.cpp`, and `src/storage/compression/` (`uncompressed.cpp`, `fixed_size_uncompressed.cpp`, `validity_uncompressed.cpp`, `string_uncompressed.cpp`, `numeric_constant.cpp`, `rle.cpp`, `bitpacking.cpp`, `dictionary_compression.cpp`, `fsst.cpp`), with `third_party/fsst` (MIT) for the FSST symbol table, and `src/include/duckdb/storage/compression/alp/` (`alp_constants.hpp`, `alp_compress.hpp`, `alp_scan.hpp`, `algorithm/alp.hpp`) and `alprd/` (`alprd_constants.hpp`, `alprd_compress.hpp`, `alprd_scan.hpp`, `algorithm/alprd.hpp`) for the ALP and ALPRD segments, whose algorithms are those of the ALP paper (Afroozeh, Kuffó and Boncz, *ALP: Adaptive Lossless floating-Point Compression*, SIGMOD 2024); for the data source, the name DuckDB's ODBC driver registers (DuckDB's ODBC documentation) and Microsoft Learn's *ODBC* connector page for Power BI / Power Query (the ODBC Navigator, `HierarchicalNavigation`), with the Power Query M reference for `Odbc.DataSource` and `Odbc.Query` |
| Method | BIcraft's own Rust reader written from the layouts in those files; no DuckDB code is ported. DuckDB's command-line shell v1.5.6 wrote the test fixtures from synthetic SQL (`crates/duckdb/tests/fixtures/make.sql`, `SOURCE.txt`) and is not a dependency |
| Date | 2026-12-16 |

The reader works on an in-memory image of the whole file (at most 4 GiB, `MAX_FILE_BYTES`; the
M evaluator's byte cap applies first). It reads what a checkpoint wrote; changes still in the
`.wal` file next to the database are not applied, so a non-empty `.wal` is refused with a message
saying to run `CHECKPOINT` in DuckDB (or close it) first.

## API

```rust
let db = Database::open(bytes)?;     // header, catalog; every block's checksum checked when read
db.schemas();                        // ["main", "sales", …] in catalog order
db.tables();                         // &[TableInfo]: schema, name, columns (type, unsupported reason), rows
db.views();                          // &[ViewInfo]: schema, name, columns, the table a trivial view reads, SQL
let t = db.table("main", "people")?; // names compared without regard to case
for row in db.rows(t, &[0, 1, 2])? { let row: Vec<Value> = row?; }
```

## File layout (storage version 64)

| Part | Layout |
|---|---|
| Main header (offset 0, 4096 bytes) | an 8-byte checksum, `DUCK` at offset 8, the storage version (u64, little-endian), flags (bit 0: encrypted), then the writing library's version as a 32-byte string |
| Database headers (offsets 4096 and 8192) | checksum, then iteration, the metadata block pointer of the catalog, the free list, the block count, the block allocation size, the vector size and the serialization compatibility; the header with the higher iteration is the live one |
| Blocks (from 12288) | `block_alloc_size` bytes each (16 KiB to 256 KiB, a power of two; 256 KiB by default), an 8-byte checksum then the data; block `n` at `12288 + n × size` |
| Checksum | start at 5381; for each little-endian 8-byte word of the data (a whole number of words in every header and block), `h ^= word × 0xbf58476d1ce4e5b9` (wrapping) |
| Metadata | a block split into 64 sub-blocks; a pointer holds the block id in its low 56 bits and the sub-block in its top 8; each sub-block starts with the pointer of the next (`u64::MAX` ends the chain) |

The storage version is 64 for files written by DuckDB v0.9.0 to v1.1.3 and by every later release
by default. A file attached with `STORAGE_VERSION 'v1.2.0'` or later holds 65 (v1.2), 66 (v1.3),
67 (v1.4) or 68 (v1.5); the reader refuses those by number, suggesting to re-export the database
or attach it with `STORAGE_VERSION 'v1.0.0'`. Files encrypted by DuckDB are refused.

## Serialization

DuckDB's binary serializer writes objects as a sequence of fields, each a `u16` field id then
its value, and `0xFFFF` ending the object. Unsigned integers are LEB128, signed ones SLEB128, a
hugeint its signed upper half then its unsigned lower half; strings and blobs a length then
the bytes; lists a count then the items; a nullable pointer a `bool` byte then the object; a map
a list of objects `{0: key, 1: value}`. Fields a reader does not know make the file
unreadable; the reader names the field and its class (a newer DuckDB feature) rather than
guessing.

The catalog is a list of entries (schemas, tables, views, sequences, types, macros, indexes),
each with its kind and its create info. A table entry is followed by its table data pointer:

- the table statistics (per column its base statistics and distinct-count sketch; a table sample),
  skipped;
- the row-group count, a raw `u64`;
- each row group: its start, its row count, one metadata pointer per column, and the pointers of
  its delete information.

A column's data is a list of data pointers (row start, count, block pointer, compression id,
statistics, segment state) and, for a nullable column, the same for its validity. Generated
columns have no data.

## Compressions

| Id | Name | Read | Layout |
|---|---|---|---|
| 1 | Uncompressed | yes | fixed-size values one after the other; strings as below |
| 2 | Constant | yes | no data: the segment's statistics hold the value (or say every row is NULL) |
| 3 | RLE | yes | a `u64` offset of the run counts, the values, then a `u16` count per value |
| 4 | Dictionary | yes | a 20-byte header (dictionary size and end, index buffer offset and count, bit width), the bit-packed selection, the index buffer of string ends, the dictionary from the block's end |
| 6 | BitPacking | yes | a `u64` end of the metadata, then groups of 2048 values; each group's `u32` entry (read backward from the end, `mode << 24 | offset`) chooses CONSTANT, CONSTANT_DELTA, DELTA_FOR or FOR; values bit-packed least significant bit first in blocks of 32 |
| 7 | FSST | yes | a 16-byte header (dictionary size and end, bit width of the lengths, symbol table offset), the bit-packed lengths, the FSST symbol table (version 20190218), the compressed strings |
| 10 | ALP | yes | FLOAT and DOUBLE as scaled integers ([ALP](#alp)) |
| 11 | ALPRD | yes | FLOAT and DOUBLE split into a dictionary-coded left part and a bit-packed right part ([ALPRD](#alprd)) |
| 8, 9 | Chimp, Patas | no | refused by name; deprecated: v1.5.6 refuses to force them |
| 12, 13, 14, 15 | ZSTD, Roaring, Empty, DictFSST | no | refused by name; v1.5.6 does not write them in storage version 64 files (forced, it falls back to the others) |

Uncompressed strings start with a dictionary size and end, then one `i32` end offset per row;
a negative offset marks a string kept outside the block: a block id and offset, then a `u32`
length and the bytes, spread over overflow blocks whose last 8 bytes name the next block.

Deletes, per row group: a count of 2048-row vectors, then for each its index and type: every row
from a start deleted (CONSTANT), a mask (VECTOR: a 256-byte bitmap, or a list of the valid or
invalid indexes), or none (EMPTY). Deleted rows are skipped.

### ALP

ALP (id 10) stores each FLOAT or DOUBLE as an integer that, scaled by powers of ten, gives the
value back exactly; the values that do not come back are exceptions, kept as they are. DuckDB
writes ALP and ALPRD segments only in full-size (256 KiB) blocks; with smaller blocks it falls
back to Uncompressed. NULL rows hold a value chosen by the writer; the column's validity mask
says which rows are NULL.

| Part | Layout |
|---|---|
| Segment header | a `u32`: the end of the metadata, counted from the segment's start |
| Vectors | from offset 4, one after the other, each of 1024 values (the segment's last one fewer) |
| Metadata | one `u32` per vector, the offset of its data from the segment's start, written backward: vector 0's at the metadata end − 4, vector 1's at − 8, and so on. When the segment fills less than 80 % of its block, the writer moves the metadata down after the data (aligned to 8 bytes) and the segment ends there |

A vector of `n` values:

| Field | Size | Meaning |
|---|---|---|
| exponent `e` | `u8` | at most 18 for DOUBLE, 10 for FLOAT; 255 means the `n` values follow as they are (4 or 8 bytes each) and nothing else |
| factor `f` | `u8` | at most `e` |
| exception count | `u16` | at most `n` |
| frame of reference | `u64` | added to every packed integer |
| bit width `w` | `u8` | at most 64 |
| packed integers | ⌈n/32⌉ × 32 × `w` / 8 bytes | `n` integers minus the frame, bit-packed least significant bit first in groups of 32, as BitPacking packs them |
| exceptions | count × 4 or 8 bytes | the values as they are |
| positions | count × `u16` | each exception's index in the vector, below `n` |

Each value is `(packed + frame)` (wrapping, read as a signed 64-bit integer), converted to the
column's type, times `10^f` converted to the type, times the type's nearest value to `10^−e`:
two multiplications in the column's own type (FLOAT in single precision), in that order, so the
result is bit for bit what DuckDB's scan gives. Exceptions then replace the values at their
positions (NaN, infinities, −0.0, and values the vector's exponent and factor do not give back).
DuckDB writes the 255 marker only when the stored form would be larger and the database's
serialization version is 7 or more (`alp_compress.hpp`); a file written with the default
compatibility (`storage_compatibility_version` v0.10.2, storage version 64) always holds the
compressed form. The reader reads both, and ALPRD's marker below likewise.

### ALPRD

ALPRD (id 11) is the fallback for values ALP cannot make integers (high-precision measures,
results of `sqrt` or division): each value's bit pattern is cut in two, a right part of the low
`r` bits, bit-packed as is, and a left part of the high bits (at most 16), coded through a
dictionary of at most 8 left parts per segment.

| Part | Layout |
|---|---|
| Segment header | a `u32` metadata end, then `u8` right bit width `r` (below the type's 32 or 64 bits), `u8` left bit width `l` (the dictionary index width, 1 to 3 as DuckDB writes it), `u8` dictionary size (at most 8), and the dictionary: one `u16` left part per entry |
| Vectors, metadata | as ALP's, from the end of the dictionary |

A vector of `n` values: a `u16` exception count (65535 means the `n` values follow as they are),
the left indexes packed with width `l`, the right parts packed with width `r` (both in groups
of 32, least significant bit first), then the exceptions (count × `u16` left parts) and their
positions (count × `u16`). Each value's bits are `(dictionary[index] << r) | right`, in 32 or
64 bits. A value whose left part is not in the dictionary is an exception: its packed index is
the dictionary size or past it (cut to `l` bits, so it may also name an entry) and the exception
gives its left part. The reader refuses an index past the dictionary that no exception covers.

Both readers check every offset against the segment, the exponent, factor and bit widths against
their limits, the exception count against `n` and each position against `n`; a hostile segment
is an error naming the compression and the field.

### What DuckDB chooses for a realistic table

With default settings (no forced compression), DuckDB v1.5.6 wrote this synthetic sales-like
table of 250,000 rows (three row groups) with these compressions, by `pragma_storage_info`
(segments counted over the three row groups). The file is 7.6 MB, 2.6 MB gzipped, too large to
commit; BIcraft read every row on 2026-12-16, each ALP and ALPRD value bit for bit equal to the
value recomputed from the SQL and the NULL counts equal to DuckDB's.

```sql
ATTACH 'sales.duckdb' AS f;
CREATE TABLE f.sales AS SELECT
    range::BIGINT AS order_id,
    (DATE '2022-01-01' + (range // 300)::INTEGER) AS order_date,
    ((range * 7919) % 5000 + 1)::INTEGER AS customer_id,
    ((range * 31) % 250 + 1)::SMALLINT AS product_id,
    ((range * 13) % 9 + 1)::TINYINT AS quantity,
    (((range * 104729) % 100000) / 100.0)::DECIMAL(10,2) AS unit_price,
    CASE WHEN range % 23 = 0 THEN NULL ELSE ((range * 2654435761) % 1000000) / 100.0 END::DOUBLE AS amount,
    (((range * 48271) % 1000) / 1000.0)::DOUBLE AS discount_rate,
    sqrt(range + 1)::DOUBLE AS score,
    ((range * 37) % 1000 / 10.0)::FLOAT AS weight,
    ['north', 'south', 'east', 'west', 'centre'][range % 5 + 1] AS region,
    CASE WHEN range % 7 = 0 THEN NULL ELSE 'Customer note ' || (range % 997) || ': delivered to depot '
        || ['Lyon', 'Paris', 'Nantes', 'Lille'][range % 4 + 1] || ' after ' || (range % 13) || ' days' END AS note,
    TIMESTAMP '2022-01-01 08:00:00' + to_seconds(range * 37) AS updated_at,
    (range % 3 = 0) AS is_return
FROM range(250000);
CHECKPOINT f;
SELECT column_name, segment_type, compression, count(*) FROM pragma_storage_info('f.sales') GROUP BY ALL;
```

| Column | Type | Data segments | Validity |
|---|---|---|---|
| order_id, customer_id, product_id, quantity | BIGINT, INTEGER, SMALLINT, TINYINT | BitPacking (3 each) | Constant |
| order_date | DATE | RLE (3) | Constant |
| unit_price | DECIMAL(10,2) | BitPacking (5) | Constant |
| amount | DOUBLE, with NULLs | ALP (5) | Uncompressed |
| discount_rate | DOUBLE | ALP (3) | Constant |
| score | DOUBLE (`sqrt`) | ALPRD (9) | Constant |
| weight | FLOAT | ALP (5) | Constant |
| region | VARCHAR, 5 values | Dictionary (3) | Constant |
| note | VARCHAR, with NULLs | FSST (11) | Uncompressed |
| updated_at | TIMESTAMP | BitPacking (3) | Constant |
| is_return | BOOLEAN | BitPacking (3) | Constant |

Every compression it holds is one the reader decodes: no column of this table is refused.

## Types

| DuckDB | Read as | M type ([As a data source](#as-a-data-source)) |
|---|---|---|
| BOOLEAN | `Bool` | `logical` |
| TINYINT, SMALLINT, INTEGER, BIGINT | `Int` | `Int8.Type`, `Int16.Type`, `Int32.Type`, `Int64.Type` |
| UTINYINT, USMALLINT, UINTEGER | `UInt` | `Byte.Type`, `Int32.Type`, `Int64.Type` |
| UBIGINT, HUGEINT, UHUGEINT | `UInt`, `Int128`, `UInt128` | `number` |
| FLOAT, DOUBLE | `Float`, `Double` | `Single.Type`, `Double.Type` |
| DECIMAL(w, s) | `Decimal` (stored as 16, 32, 64 or 128-bit integers by width) | `Decimal.Type` (a value past 28 digits as a double) |
| VARCHAR, BLOB | `Text`, `Blob` | `text`, `binary` |
| DATE | days since 1970-01-01 | `date` |
| TIME | microseconds since midnight | `time` (to the millisecond) |
| TIMESTAMP, TIMESTAMP_S, TIMESTAMP_MS | microseconds since 1970-01-01 | `datetime` (to the millisecond) |
| TIMESTAMPTZ | microseconds since 1970-01-01 UTC | `datetimezone` at +00:00 |

DuckDB's infinite dates and timestamps, and any value outside M's years 1 to 9999, are error
cells. TIMESTAMP_NS, INTERVAL, UUID, ENUM, LIST, STRUCT, MAP, ARRAY, UNION, BIT and other types
are not read: the column keeps its place and each of its cells is an error naming the column and
its type. A generated column's cells say BIcraft does not compute it.

## As a data source

Power BI Desktop has no DuckDB connector: with DuckDB's ODBC driver installed it reads a
DuckDB file through its ODBC connector. BIcraft writes the same M and evaluates it itself:

```
let
    Source = Odbc.DataSource("driver={DuckDB Driver};database=C:\data\shop.duckdb", [HierarchicalNavigation=true]),
    shop_Database = Source{[Name="shop",Kind="Database"]}[Data],
    main_Schema = shop_Database{[Name="main",Kind="Schema"]}[Data],
    people_Table = main_Schema{[Name="people",Kind="Table"]}[Data]
in
    people_Table
```

- `Odbc.DataSource` and `Odbc.Query` run when the connection string (text, or a record of text
  fields) names `driver=DuckDB Driver` (compared without regard to case, braces allowed) and a
  `database=` file; `:memory:` and an empty name are refused. The file is read as `File.Contents`
  reads one (the file roots, a relative path from the first root, the byte cap, the refresh
  stamps, the privacy firewall and Data source settings as a `file` source). Any other driver or a
  DSN stays an external source, never run.
- With `HierarchicalNavigation=true` the navigation goes database (`Kind` "Database", named by
  the file's stem, as DuckDB names an attached file), its schemas ("Schema"), then each schema's
  tables ("Table") then views ("View"), every level with `Name`, `Data` and `Kind` (the item level
  also `Schema` and `Item`). Without it, one table of every table and view with `Name`, `Data`,
  `Schema`, `Item`, `Kind`. `CreateNavigationProperties` is accepted; other options are refused.
  Each table's `Data` is read the first time it is used.
- A view that is `SELECT * FROM` one table, without modifiers, loads that table; another view is
  listed and its `Data` is the error saying BIcraft does not run SQL views.
- `Odbc.Query` runs only `SELECT * FROM [schema.]table` (names may be quoted; `main` by
  default); anything else is refused as unsupported (BIcraft has no SQL engine).
- Get data's *DuckDB database* entry and `source.navigate {kind: duckdb}` (`.duckdb`, `.ddb`, or
  the kind for another extension such as `.db`, which alone reads as SQLite) list every schema's
  tables and views with the query above; an item whose name another schema also has is named
  `schema.name`. No type step: the file types its columns.

The Navigator's shape and the M follow Learn's ODBC page; they were not compared with Desktop
(no DuckDB ODBC driver installed).

## Limits

- Storage version 64 only; no WAL replay; no encrypted files.
- Compressions Chimp, Patas, ZSTD, Roaring, Empty and DictFSST, and BitPacking of 128-bit values,
  are refused by name when a column read needs them; the table's other columns still read through
  the reader's API, but an M table needs all of its readable columns.
- At most 16 M row groups per table and 1 M rows per row group (`MAX_ROW_GROUP_ROWS`); decoded
  text at most 256 MiB per column and row group; overflow strings, metadata chains and dictionary
  reads are bounded by the file's size and checked for loops.
- Every block's checksum is checked when the block is read; a damaged or cut file is an error,
  never a crash (fuzz target `duckdb_database` and a smoke test, [fuzzing.md](../fuzzing.md)).
