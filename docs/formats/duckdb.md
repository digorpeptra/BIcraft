# DuckDB database files (as a data source)

| | |
|---|---|
| Used for | Users' own DuckDB database files in Get data (issue #30), read through `Odbc.DataSource` and `Odbc.Query` when the connection string names DuckDB's ODBC driver ([As a data source](#as-a-data-source)) |
| Crate | `bicraft-duckdb` (layer L0, no workspace dependencies) |
| Sources | DuckDB's own source code, MIT licence, release v1.5.6 (commit `069cc9f9b5be802405797faecc284961b07c70ef` of `duckdb/duckdb`), and release v2.0.1 (commit `8d78114e90`, from the source package of `duckdb` 2.0.1 on PyPI) for storage version 69, read as documentation of the file format: `src/storage/storage_info.cpp` and `src/include/duckdb/storage/storage_info.hpp` (headers, storage versions), `src/storage/single_file_block_manager.cpp` (database headers, blocks, checksums), `src/storage/metadata/metadata_reader.cpp` (metadata blocks), `src/common/serializer/binary_serializer.cpp` and `binary_deserializer.cpp` (field encoding), `src/storage/serialization/serialize_*.cpp` (the catalog, types, statistics and table data), `src/storage/checkpoint_manager.cpp`, `src/storage/table/row_group.cpp`, `column_data.cpp`, `row_version_manager.cpp`, `list_column_data.cpp`, `array_column_data.cpp` and `struct_column_data.cpp` (nested columns), `src/common/types/uuid.cpp`, `src/include/duckdb/common/types/interval.hpp` and `src/include/duckdb/common/extra_type_info.hpp` (UUID, INTERVAL and ENUM values), `src/include/duckdb/common/types/datetime.hpp` (TIME_NS and TIME WITH TIME ZONE), `src/common/types/bit.cpp`, `src/common/types/bignum.cpp` and `src/include/duckdb/common/types/bignum.hpp` (BIT and BIGNUM values), `src/storage/statistics/geometry_stats.cpp` (GEOMETRY statistics), `src/storage/data_pointer.cpp`, `src/storage/serialization/serialize_storage.cpp` and `src/storage/table/column_data_checkpointer.cpp` (what serialization versions 4 to 7 change), and `src/storage/compression/` (`uncompressed.cpp`, `fixed_size_uncompressed.cpp`, `validity_uncompressed.cpp`, `string_uncompressed.cpp`, `numeric_constant.cpp`, `rle.cpp`, `bitpacking.cpp`, `bitpacking_hugeint.cpp`, `dictionary_compression.cpp`, `fsst.cpp`, `dict_fsst.cpp`, `dict_fsst/compression.cpp` and `dict_fsst/decompression.cpp` with `src/include/duckdb/storage/compression/dict_fsst/common.hpp`, `empty_validity.cpp` with `src/include/duckdb/storage/compression/empty_validity.hpp`, `roaring/common.cpp`, `roaring/metadata.cpp`, `roaring/scan.cpp` and `roaring/compress.cpp` with `src/include/duckdb/storage/compression/roaring/roaring.hpp`, `zstd.cpp` with `src/include/duckdb/storage/compression/zstd/zstd.hpp`), with `third_party/fsst` (MIT) for the FSST symbol table, and `src/include/duckdb/storage/compression/alp/` (`alp_constants.hpp`, `alp_compress.hpp`, `alp_scan.hpp`, `algorithm/alp.hpp`) and `alprd/` (`alprd_constants.hpp`, `alprd_compress.hpp`, `alprd_scan.hpp`, `algorithm/alprd.hpp`) for the ALP and ALPRD segments, whose algorithms are those of the ALP paper (Afroozeh, Kuffó and Boncz, *ALP: Adaptive Lossless floating-Point Compression*, SIGMOD 2024), and `src/include/duckdb/storage/compression/chimp/` (`chimp.hpp`, `chimp_scan.hpp`, `algorithm/chimp128.hpp`, `bit_reader.hpp`, `flag_buffer.hpp`, `leading_zero_buffer.hpp`, `packed_data.hpp`, `ring_buffer.hpp`, `chimp_utils.hpp`, `byte_reader.hpp`) and `patas/` (`shared.hpp`, `patas_scan.hpp`, `algorithm/patas.hpp`) for the Chimp and Patas segments, whose algorithm is that of the Chimp paper (Liakos, Papakonstantinopoulou and Kotidis, *Chimp: Efficient Lossless Floating Point Compression for Time Series Databases*, VLDB 2022); for the data source, the name DuckDB's ODBC driver registers (DuckDB's ODBC documentation) and Microsoft Learn's *ODBC* connector page for Power BI / Power Query (the ODBC Navigator, `HierarchicalNavigation`), with the Power Query M reference for `Odbc.DataSource` and `Odbc.Query`; for the write-ahead log, `src/storage/write_ahead_log.cpp`, `src/storage/wal_replay.cpp`, `src/include/duckdb/common/enums/wal_type.hpp`, `src/storage/storage_manager.cpp` (the log's file names), `src/common/checksum.cpp`, `src/common/types/data_chunk.cpp`, `src/common/types/vector.cpp` (serialized vectors) and `src/storage/table/column_data.cpp` (row groups a log names), with `src/storage/serialization/serialize_parse_info.cpp`, `serialize_parsed_expression.cpp`, `src/include/duckdb/parser/parsed_data/alter_info.hpp` and `alter_table_info.hpp` for its ALTER entries |
| Method | BIcraft's own Rust reader written from the layouts in those files; no DuckDB code is ported. ZSTD frames (RFC 8878) are decoded by the `ruzstd` crate (MIT, crates.io), as in the Parquet reader. DuckDB's command-line shell v1.5.6 wrote the test fixtures from synthetic SQL (`crates/duckdb/tests/fixtures/make.sql`, `SOURCE.txt`), and its shell v0.9.2 (commit `3c695d7ba94d95d9facee48d395f46ed0bd72b46`, the last release that writes Chimp and Patas) wrote `chimp.duckdb` (`make-v0.9.2.sql`); neither is a dependency, and no v0.9.2 source was read |
| Date | 2026-12-16; nested, ENUM, INTERVAL, UUID and TIMESTAMP_NS columns, Chimp, Patas and 128-bit BitPacking, storage versions 65 to 68 with DictFSST, Empty, Roaring and ZSTD, the write-ahead log, its ALTER entries and STRUCT field updates 2026-12-17; TIME_NS, TIME WITH TIME ZONE, BIT, BIGNUM and GEOMETRY statistics 2026-12-21; storage version 69 (DuckDB 2.0) and TIMESTAMPTZ_NS 2026-12-23 |

The reader works on an image held in memory, or on a file left on the disk, whose blocks are read as its tables are
([as for SQLite](sqlite.md#reading-from-the-disk), from 32 MiB on). It reads what a checkpoint wrote, then applies the changes
still in the `.wal` file next to the database ([Write-ahead log](#write-ahead-log)); a change it
does not apply makes it refuse the log by name, with a message saying to run `CHECKPOINT` in
DuckDB (or close it) first, rather than give rows the log has changed.

## API

```rust
let db = Database::open(bytes)?;     // header, catalog; every block's checksum checked when read
db.schemas();                        // ["main", "sales", …] in catalog order
db.tables();                         // &[TableInfo]: schema, name, columns (type, unsupported reason), rows
db.views();                          // &[ViewInfo]: schema, name, columns, the table a trivial view reads, SQL
db.replay_wal(&wal_bytes)?;          // the .wal's committed changes, before reading rows
let t = db.table("main", "people")?; // names compared without regard to case
for row in db.rows(t, &[0, 1, 2])? { let row: Vec<Value> = row?; }
let groups = db.groups(t, &[0, 1, 2])?; // row group by row group, as typed columns, from any thread
```

## File layout (storage versions 64 to 69)

| Part | Layout |
|---|---|
| Main header (offset 0, 4096 bytes) | an 8-byte checksum, `DUCK` at offset 8, the storage version (u64, little-endian), flags (bit 0: encrypted), then the writing library's version as a 32-byte string |
| Database headers (offsets 4096 and 8192) | checksum, then iteration, the metadata block pointer of the catalog, the free list, the block count, the block allocation size, the vector size and the serialization compatibility; the header with the higher iteration is the live one |
| Blocks (from 12288) | `block_alloc_size` bytes each (16 KiB to 256 KiB, a power of two; 256 KiB by default), an 8-byte checksum then the data; block `n` at `12288 + n × size` |
| Checksum | start at 5381; for each little-endian 8-byte word of the data (a whole number of words in every header and block), `h ^= word × 0xbf58476d1ce4e5b9` (wrapping) |
| Metadata | a block split into 64 sub-blocks; a pointer holds the block id in its low 56 bits and the sub-block in its top 8; each sub-block starts with the pointer of the next (`u64::MAX` ends the chain) |

The storage version is 64 for files written by DuckDB v0.9.0 to v1.1.3 and, by default, by v1.2 to
v1.5; DuckDB 2.0 writes 69 by default, and keeps the version of a file it opens. A file attached with `STORAGE_VERSION 'v1.2.0'` or later holds 65 (v1.2), 66 (v1.3),
67 (v1.4) or 68 (v1.5) (`storage_info.cpp`). The headers keep their layout; from version 65 the
database header's last field is the serialization version of the catalog and table data, 4, 5,
6 or 7 (version 64 has none and serializes as version 1). What those versions change for the
reader:

| Serialization | Change |
|---|---|
| 4 (v1.2) | ZSTD and Roaring may be written |
| 5 (v1.3) | strings are DictFSST instead of Dictionary or FSST |
| 6 (v1.4) | a row group's pointer may add fields 104 to 107 (extra metadata blocks), which the reader skips |
| 7 (v1.5) | a data pointer no longer holds its first row (field 100), which the reader does not need; a view's column comments move from field 205 to 206; BOOLEAN may be Roaring |

### Storage version 69 (DuckDB 2.0)

The main header's version is 999 whatever the version, which the database header's last field
holds in the serialization version's place (69; `SetStorageVersionInDatabaseHeader`). The
compressions and their layouts are those of version 68. What changes in the catalog and the table data
(`serialize_*.cpp`, `string_stats.cpp`, `numeric_stats.cpp`, `table_data_writer.cpp`):

| Where | Change |
|---|---|
| Names of tables, views, schemas | one path, {100 a list of names}: field 111 of a create info in place of 101 and 102 (the catalog, the schemas from the outermost, the name; a schema's own path ends with an empty name), 206 of an ALTER statement, 205 of a table reference. Schemas may lie inside others: BIcraft names one with its parents, `outer.inner`, where DuckDB's own lists give `inner` alone, so that two of the same name stay apart |
| String statistics | 204 the longest length, 205 the minimum and maximum in one blob, 206 flags and lengths packed in one number, 207 the total length, in place of 200 to 203 |
| INTERVAL statistics | 200 and 201, a minimum and a maximum {1 months, 2 days, 3 microseconds}, so an INTERVAL column may be Constant |
| Data pointer | 106 the segment's size in bytes, optional |
| Table entry | 105 the next row id. Row ids are no longer positions: whole row groups of deleted rows go away at a checkpoint and the rows after them keep their ids, each row group starting at its field 100 |
| Expressions | a constant is a literal, {100 kind, 101 text} in field 201; a cast names its type (field 203, a type expression); function and window arguments are {100 name, 101 expression} (209, 218) |
| Triggers | catalog kind 11, their action a query of kind 7 (UPDATE), 8 (DELETE) or 9 (INSERT): read past, since what a trigger wrote is in the tables |

The reader reads versions 64 to 69 and refuses a higher one by number. Files encrypted by DuckDB
are refused.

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
statistics, segment state) and, for a nullable column, the same for its validity.
[Generated columns](#generated-columns) have no data.

Nested columns (`column_data.cpp`, `PersistentColumnData`) add field 102, their children, each
a column of its own with its segments and validity:

| Type | Own segments | Field 102 | Row `i` |
|---|---|---|---|
| LIST, MAP | one `u64` per row: the end of its elements in the element column, counted from the row group's first element (`list_column_data.cpp`); a NULL or empty list ends where the previous one did | the element column | elements from the previous row's end to its own |
| ARRAY(n) | none | the element column, `n` elements per row, NULL rows included (`array_column_data.cpp`) | elements `i·n` to `i·n + n` |
| STRUCT | none | a list of field columns, one per field in type order (`struct_column_data.cpp`) | each field's row `i` |
| UNION | none | as STRUCT; the first field is the tag (`UTINYINT`), then one field per member | the member the tag names |

A MAP is stored as a LIST of STRUCT(key, value). Validity applies at every level: a NULL list,
a NULL struct, and NULL elements and fields each have their own mask. The element column's
statistics come inside the list's or array's, a struct's fields' in a list inside the
struct's.

## Compressions

| Id | Name | Read | Layout |
|---|---|---|---|
| 1 | Uncompressed | yes | fixed-size values one after the other; strings as below |
| 2 | Constant | yes | no data: the segment's statistics hold the value (or say every row is NULL) |
| 3 | RLE | yes | a `u64` offset of the run counts, the values, then a `u16` count per value |
| 4 | Dictionary | yes | a 20-byte header (dictionary size and end, index buffer offset and count, bit width), the bit-packed selection, the index buffer of string ends, the dictionary from the block's end |
| 6 | BitPacking | yes | a `u64` end of the metadata, then groups of 2048 values; each group's `u32` entry (read backward from the end, `mode << 24 | offset`) chooses CONSTANT, CONSTANT_DELTA, DELTA_FOR or FOR; values bit-packed least significant bit first in blocks of 32. For HUGEINT and UHUGEINT (`bitpacking_hugeint.cpp`) the frame, step and constant are 16 bytes, widths reach 128 bits, and the bits run on in the same stream; DuckDB writes it only in 256 KiB blocks |
| 7 | FSST | yes | a 16-byte header (dictionary size and end, bit width of the lengths, symbol table offset), the bit-packed lengths, the FSST symbol table (version 20190218), the compressed strings |
| 10 | ALP | yes | FLOAT and DOUBLE as scaled integers ([ALP](#alp)) |
| 11 | ALPRD | yes | FLOAT and DOUBLE split into a dictionary-coded left part and a bit-packed right part ([ALPRD](#alprd)) |
| 8, 9 | Chimp, Patas | yes | FLOAT and DOUBLE XORed with an earlier value ([Chimp and Patas](#chimp-and-patas)); deprecated: written up to v0.9.2, still read by v1.5.6, which refuses to force them |
| 14 | Empty | yes | a NULL mask with no data: the column's DictFSST strings record its NULLs (entry 0), so DuckDB writes this mask in their place |
| 15 | DictFSST | yes | strings from storage version 66 on ([DictFSST](#dictfsst)) |
| 13 | Roaring | yes | NULL masks from storage version 65 on, BOOLEAN from 68 ([Roaring](#roaring)); DuckDB chooses it by default for masks with few NULLs or long runs |
| 12 | ZSTD | yes | VARCHAR from storage version 65 on, never in version 64 files ([ZSTD](#zstd)); DuckDB chooses it by default only for long strings |
| 5 | PFOR_DELTA | no | refused by name; named in DuckDB's list of compressions, but no release writes it |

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

### DictFSST

DictFSST (id 15) is the string compression of storage versions 66 and later (`dict_fsst/`):

| Part | Layout |
|---|---|
| Header (16 bytes) | `u32` dictionary size in bytes, `u32` entry count, `u8` mode, `u8` bit width of the entry lengths, `u8` bit width of the row indexes, a pad byte, `u32` FSST table size |
| Dictionary | from byte 16: the entries one after the other, each `length` bytes |
| FSST table | at the next multiple of 8, in the same format as FSST segments |
| Entry lengths | at the next multiple of 8: one per entry, bit-packed (groups of 32, least significant bit first) |
| Row indexes | at the next multiple of 8: one per row, bit-packed the same way |

Entry 0 has length 0 and stands for NULL: a row whose index is 0 is NULL, whatever the column's
NULL mask says, and DuckDB then writes the mask as Empty. Modes: 0 keeps the entries as they
are; 1 FSST-encodes each entry (DuckDB switches to it when a segment fills and encoding saves at
least 4096 bytes); 2 FSST-encodes one entry per row, row `i` being entry `i + 1`, with no row
indexes (chosen only for row groups whose strings are all different and none NULL). The reader
refuses another mode, an entry count of 0 or above the rows plus one, a row index past the
entries, and any part past the segment's block.

### Roaring

Roaring (id 13) holds a NULL mask, or from storage version 68 a BOOLEAN column, as the rows that
are set (hold a value, or are true) in containers of 2048 rows (`roaring/`). The segment starts
with a `u64` offset of the metadata, counted from byte 8, where the containers' data starts.

| Part | Layout |
|---|---|
| Kinds | 2 bits per container, bit-packed in groups of 32: bit 1 a run container, bit 0 inverted |
| Run counts | 7 bits per run container, bit-packed in groups of 32 |
| Sizes | a byte per other container: its count of listed rows, or 249 for a bitmap |

The containers' data follow one another from byte 8, each aligned as its kind needs:

| Container | Data |
|---|---|
| Bitmap | 256 bytes at an 8-byte boundary: bit `i` (least significant first) set for a set row |
| Rows, fewer than 8 | a `u16` per row at a 2-byte boundary: inverted, the rows not set; otherwise the rows set |
| Rows, 8 to 248 | 8 bytes, the count of rows in each 256-row part, then a byte per row: its offset in its part |
| Runs, fewer than 4 | `(u16 start, u16 length)` at a 4-byte boundary: rows `start` to `start + length` included |
| Runs, 4 to 123 | 8 part counts, then two bytes per run (its first row and the row after it, each an offset in its part); a run's rows are not set |

In the part-count forms, values take their parts in order: each part's count says how many of
the next values lie in it, and a value past every count lies at row 2048. A run still open when
its container ends is written one row longer in the `(start, length)` form; it ends with its
container. The reader refuses a run that ends before it starts or past its container, a row past
its container, more runs or rows than DuckDB writes, and any data past the block.

### ZSTD

ZSTD (id 12) holds VARCHAR strings (`zstd.cpp`) in vectors of 2048 strings (the last one
shorter), each a zstd frame of its strings put end to end. NULL rows hold empty strings; the
column's NULL mask says which. The segment starts with its vectors' metadata, each array at a
boundary of its type's size:

| Part | Layout |
|---|---|
| Pages | an `i64` per vector: the block where it starts, or -1 for the segment's own block |
| Offsets | a `u32` per vector: where it starts in that block (counted from the segment's start in its own block) |
| Sizes | a `u64` per vector: its strings' total length |
| Compressed sizes | a `u64` per vector: its frame's length |

A vector starts at its offset rounded up to 4 bytes with a `u32` length per string, then its
frame. A frame that does not fit in its block (the vector's unaligned offset plus its lengths
and frame past the block's size less 8) fills the block up to its last 8 bytes, which hold the
next block's id; each following block holds the next part of the frame, up to its size less 8,
then the next id right after the part. The segment's state (data pointer field 105) lists those
blocks; the reader follows the ids. The next vector starts where the last one ended, so it may
start on one of those blocks. The reader decodes each frame to its strings' total length and
refuses metadata past the block, a frame larger than the file, a block id past the file, a frame
that is not zstd, and one that decodes to fewer bytes than its strings' lengths.

### Chimp and Patas

Chimp (id 8) and Patas (id 9) store each FLOAT or DOUBLE as its bit pattern XORed with an
earlier value of the segment, in groups of 1024 values. Both segments start with a `u32` end of
the metadata; each group's metadata is read backward from there, group after group. Values are
32-bit for FLOAT and 64-bit for DOUBLE. Both keep the last 128 values of the segment in a ring,
and a value may refer to any of them.

**Chimp.** The values are one bit stream, read most significant bit first, from byte 4 of the
segment and running on from group to group. A group's metadata, read backward: a `u32` data
offset (not needed for a full read), a `u8` count `b` of leading-zero blocks (at most 128), `3b`
bytes of blocks (each a 24-bit little-endian word of eight 3-bit codes, code `i` at bit `3i`),
⌈(n − 1)/4⌉ bytes of 2-bit flags (four per byte, the first in the high bits; a group's first
value has none), then one `u16` per flag 1. Before these `u16`s, the cursor drops one more byte
when the address in the block is odd. The 3-bit codes stand for 0, 8, 12, 16, 18, 20, 22 and 24
leading zeros. A `u16` holds a ring index (bits 9–15), a leading-zero code (bits 6–8) and a
count of significant bits (bits 0–5 for DOUBLE, 0–4 for FLOAT; 0 means the full width).

A group's first value is read whole (32 or 64 bits) and goes to ring slot 0; the ring's position
restarts at 0 in each group, but its older contents stay. Then, by flag:

| Flag | Value |
|---|---|
| 0 | the ring slot named by the next 7 bits |
| 1 | the next `s` bits (the `u16`'s count), shifted left past the trailing zeros (width − `s` − leading zeros), XORed with the ring slot it names; its leading zeros become current |
| 2 | the next (width − current leading zeros) bits, XORed with the previous value |
| 3 | as 2, with the leading zeros of the next 3-bit code, which become current |

Each value after the first is the previous value of the next one and goes to the next ring slot
(position modulo 128).

**Patas.** Bytes, not bits. A group's metadata, read backward: a `u32` offset of its data from
the segment's start, then one `u16` per value: how many values back it refers to (bits 9–15),
its byte count (bits 6–8) and its trailing zeros (bits 0–5 for DOUBLE, 0–4 for FLOAT). A value
reads that many little-endian bytes (a count of 0 means the whole value when there are fewer
than 8 trailing zeros, and nothing otherwise), shifts them left by the trailing zeros, and XORs
the value that many places back in its group; the first value XORs 0.

The reader checks every offset and count against the segment and refuses a group whose flags
need more `u16`s or leading-zero codes than it holds, a significant-bit count past the width, a
Patas value that refers past its group's start or to itself, or more bytes than the type has.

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
| TIME | microseconds since midnight | `time` |
| TIME_NS | `TimeNs`, nanoseconds since midnight | `time` (to 100 ns, rounded down) |
| TIME WITH TIME ZONE | `TimeTz`: one 64-bit word, the microseconds since midnight in its top 40 bits and, in its low 24, 15:59:59 minus the offset from UTC in seconds (`dtime_tz_t`), so that the offset is `57599 - low` | `time`, the time as written; the offset is dropped (M times have none) |
| TIMESTAMP, TIMESTAMP_S, TIMESTAMP_MS | microseconds since 1970-01-01 | `datetime` |
| TIMESTAMPTZ | microseconds since 1970-01-01 UTC | `datetimezone` at +00:00 |
| TIMESTAMPTZ_NS (DuckDB 2.0) | `TimestampTzNs`, nanoseconds since 1970-01-01 UTC | `datetimezone` at +00:00 (to 100 ns, rounded down) |
| TIMESTAMP_NS | `TimestampNs`, nanoseconds since 1970-01-01 | `datetime` (to 100 ns, rounded down) |
| INTERVAL | `Interval`: months (`i32`), days (`i32`), microseconds (`i64`), 16 bytes in that order | `duration`, a month counted as 30 days as DuckDB counts one (`Interval::DAYS_PER_MONTH`), to the millisecond |
| BIT | `Bit`, stored as a string: a first byte counting the padding bits (0 to 7) at the top of the next byte, then the bits, most significant first (`bit.cpp`); read as its bits, `0` and `1`, as DuckDB prints them | `text` |
| BIGNUM | `BigNum`, stored as a string: a three-byte big-endian header holding the magnitude's length in bytes with its top bit set, then the magnitude, most significant byte first; a negative number has the header and the magnitude bitwise inverted (`bignum.cpp`) | `number`: exact while it fits 128 bits (as HUGEINT), else the nearest double; an error cell past a double's range |
| UUID | `Uuid`: a 128-bit integer whose top bit DuckDB flips so that UUIDs sort as signed integers (`uuid.cpp`); the reader flips it back | `text`, lowercase `8-4-4-4-12` as DuckDB prints it |
| ENUM | the index of the value in the type's dictionary: `u8` up to 255 values, `u16` up to 65,535, else `u32` (`EnumTypeInfo::DictType`); read as `Text` | `text` |
| LIST, ARRAY | `List` | `list` |
| STRUCT | `Struct` (field names and values) | `record` |
| MAP | `Map` (keys and values in order) | `list` of records `[Key, Value]` (keys need not be text) |
| UNION | the value of the member its tag names | `any` |
| [VARIANT](#variant) | the value, of its own type: an object as `Struct`, a list as `List` | `any`: a `record`, a `list` or a value of the types above |

DuckDB's infinite dates and timestamps, any value outside M's years 1 to 9999, and a time of
24:00:00 (which DuckDB allows) are error cells. The M types of TIME_NS, TIME WITH TIME ZONE, BIT
and BIGNUM are BIcraft's choice: what DuckDB's ODBC driver hands Desktop for them was not
observed. A BIT string or BIGNUM whose layout does not hold makes the file damaged. An ENUM index past its dictionary makes the file damaged.

### VARIANT

Since storage version 68 (DuckDB 1.5). Read from `src/common/types.cpp` (`LogicalType::VARIANT`), `src/storage/table/column_data.cpp`,
`src/storage/statistics/variant_stats.cpp`, `src/storage/table/variant/`, `src/function/scalar/variant/variant_utils.cpp` and
`src/include/duckdb/common/types/variant_visitor.hpp`; implemented in `variant.rs`.

- **The column's data** has, beside its NULL mask (101), its *store* (102) and, where DuckDB gave columns to the parts most
  rows have alike, those (103), of the type the extra data gives (99: {100 the kind, 1, 101 the type}). Statistics: {200 a
  state, 225 the store's, 230 the type of the other columns, 235 theirs}.
- **The store** is a `STRUCT(keys VARCHAR[], children STRUCT(keys_index UINTEGER, values_index UINTEGER)[], values
  STRUCT(type_id UTINYINT, byte_offset UINTEGER)[], data BLOB)`. A row's value is its first of `values`: a kind, and where
  its bytes start in `data`. Numbers, dates and the like have the bytes of a column of their type; texts (kinds 16 BLOB 17,
  BIGNUM 31, BIT 32, GEOMETRY 33) their length as a varint first; a DECIMAL (15) its digits and its scale as varints, then
  the integer; an object (29) or a list (30) the number of its children and, if any, the place of the first in `children`,
  each child the number of a value and, in an object, of a key. 0 is NULL, 1 true, 2 false, 3 to 7 TINYINT to HUGEINT, 8 to
  12 UTINYINT to UHUGEINT, 13 FLOAT, 14 DOUBLE, 18 UUID, 19 DATE, 20 TIME, 21 TIME_NS, 22 to 25 TIMESTAMP_S, _MS, in
  microseconds and _NS, 26 TIMETZ, 27 TIMESTAMPTZ, 28 INTERVAL.
- **A part with columns of its own** is `STRUCT(typed_value T, untyped_value_index UINTEGER)`, or `T` alone. `T` is a STRUCT of
  such parts for an object, a LIST of one for a list, else a type. The index is NULL where the typed value is all, 0 where the
  object has no such field, else one more than the number of a value of the store: the value itself, or the fields of the
  object that have no columns (those without a name).
- **In a `.wal`** the column is a STRUCT vector of the store's four parts.

A value nested more than 64 deep is refused. BIcraft's SQL hands a VARIANT over and does not compute with it. Checked: 6,000
rows of objects, lists and values, in columns of their own and not, as DuckDB 1.5.6 and 2.0.1 print them, and one value of each
kind (`variant.duckdb`, `variant2.duckdb`).

### Generated columns

DuckDB stores no value of a generated column: its entry in the catalog holds its expression (field 102 of
the column) as a tree of the classes above. `expr.rs` prints the tree back as SQL and BIcraft's own SQL
([local-sql.md](local-sql.md)) computes it over the columns it names, other generated columns
included, then casts it to the column's type. Read from `src/include/duckdb/common/enums/expression_type.hpp`,
`src/storage/serialization/serialize_parsed_expression.cpp` and, for 2.0, the same files of its release:

| Class | Printed as |
|---|---|
| 2 CASE (200 the WHENs {100, 101}, 201 ELSE), 3 cast (200, 201 or 203 the type), 4 column (the last name of 200) | the same |
| 5 comparison (200, 201; the kind 25 to 30) | `= <> < > <= >=` |
| 6 conjunction (200; the kind 50 AND, 51 OR) | its parts joined |
| 7 constant (200 a value, since 2.0 201 its text and kind) | a literal |
| 9 function (200 or 210 the name, 202 or 209 the arguments) | a call, an operator, or `INTERVAL n unit` for `to_days(…)` and its like |
| 10 operator | `NOT`, `IS [NOT] NULL`, `[NOT] IN`, `nullif`, `coalesce` |
| 19 BETWEEN (200 to 202) | the same |

Cells stay errors, naming what was met, when the expression has something else (`IS DISTINCT FROM`, `TRY_CAST`,
`COLLATE`, a nested type) or a function or cast BIcraft's SQL does not run (`md5`, FLOAT). Checked with every cell of
`generated.duckdb` (v1.5.6) and `generated2.duckdb` (v2.0.1) beside DuckDB's answers.

### GEOMETRY

Read since 2026-12-23 as the well-known text DuckDB prints (`crates/duckdb/src/geometry.rs`; the M type
`text` is BIcraft's choice). Sources: DuckDB's own source, release v1.5.6 (`geometry.cpp`,
`geometry.hpp`, `geo_column_data.cpp`, `column_data.cpp`, `vector.cpp`, MIT), read as documentation
of the layouts. The type is id 60, or, before storage version 68 (v1.5), a BLOB (26) whose extra
information names it GEOMETRY (101), as the `spatial` extension wrote it. A row group's column holds
one of three layouts, named by the column's extra data ({100 its kind, 2, 101 the layout}):

| Layout | Values |
|---|---|
| none given, or 0 | one blob per value, of the `spatial` extension: a byte, flags (1 Z, 2 M, 4 a bounding box; 64 and 128 another version, refused), 6 bytes, the box as two `f32` per axis, then each geometry as its kind less one (`u32`) and a count (`u32`): a point's or line's vertices, a polygon's ring sizes (`u32`, padded to 8 bytes) then its vertices, or the number of parts, which follow |
| 1 | one blob per value: little-endian well-known binary, the kind plus 1000 for Z and 2000 for M |
| 17 to 22, 33 to 38, 65 to 70, 97 to 102 | columns of coordinates, for a row group all of one kind without empty parts: the kind (1 POINT, 2 LINESTRING, 3 POLYGON, 4 MULTIPOINT, 5 MULTILINESTRING, 6 MULTIPOLYGON) plus 16 for XY, 32 XYZ, 64 XYM, 96 XYZM; stored as a STRUCT of DOUBLEs in no list (POINT), one (2, 4), two (3, 5) or three (6) |

Statistics are an extent of eight doubles, the kinds of geometry and flags as varints from storage
version 68 on, a string's before, the coordinates' own in the third layout; all are skipped. In a
`.wal` a vector of them has field 99, the layout (0 when left out), before its NULL flag. A coordinate
is printed with the fewest digits that read back as it, no `.0`, and an exponent of at least two
digits from 1e16 on and below 1e-4 (`1e+16`, `1e-05`); a point whose coordinates are all NaN is
`EMPTY`. Geometries nest at most 16 deep, as in DuckDB; bytes that are not a geometry make the file
damaged.

## Write-ahead log

DuckDB writes each committed change to `<database>.wal` and moves it into the file at the next
checkpoint (`write_ahead_log.cpp`, `wal_replay.cpp`); a database closed without one (a crash,
`PRAGMA disable_checkpoint_on_shutdown`, a change below `checkpoint_threshold`) keeps its last
changes there. BIcraft reads log version 2, which DuckDB 1.1 to 2.0 write:

| Part | Layout |
|---|---|
| Version entry | not framed: an object {100 kind 98, 101 version, 102 the database's identifier as a list of 16 bytes, 103 the checkpoint count it follows}, fields 102 and 103 from storage version 67 on |
| Entries | each a `u64` size, a `u64` checksum, then an object whose field 100 is its kind (`wal_type.hpp`) |
| Checksum | the block checksum over the whole 64-bit words, XORed with a hash of the 1 to 7 bytes left: `h = 0xe17a1465 ^ len * M`, each byte `i` XORed in shifted by `8 i`, then `h *= M; h ^= h >> 47` twice, `M = 0xc6a4a7935bd1e995` (`checksum.cpp`) |
| Identifier | the main header's bytes 116 to 132 (after the 8-byte checksum) hold the database's identifier |

| Kind | Entry | What BIcraft does |
|---|---|---|
| 1, 2 | CREATE_TABLE, DROP_TABLE | adds the table (field 101, as in the catalog) or drops it (101 schema, 102 name) |
| 3, 4 | CREATE_SCHEMA, DROP_SCHEMA | 101 the schema's name |
| 5, 6 | CREATE_VIEW, DROP_VIEW | as tables |
| 8 to 14, 21 to 24, 30, 31 | sequences, macros, types, table macros, indexes, triggers | skipped: they change no table's rows |
| 25 | USE_TABLE | 101 schema, 102 name: the table later entries change |
| 26 | INSERT_TUPLE | 101 a chunk of rows appended to the table |
| 27 | DELETE_TUPLE | 101 a chunk of one BIGINT column, the row ids |
| 28 | UPDATE_TUPLE | 101 the column path (a list of `u64`: the column, then a STRUCT's fields down to the one updated, a last 0 for a NULL mask), 102 a chunk of the new values then the row ids |
| 29 | ROW_GROUP_DATA | 101 row groups {100 list of {100 types, 101 each column's data as in a checkpoint, 102 start, 103 rows}} that DuckDB wrote to the file's blocks for a large insert; those blocks may lie past the header's block count |
| 99 | CHECKPOINT | 101 the catalog pointer of a checkpoint under way when DuckDB stopped |
| 100 | WAL_FLUSH | commits the entries since the last one |
| 20 | ALTER_INFO | 101 the statement: applied, skipped or refused by name ([ALTER entries](#alter-entries)) |
| others | unknown | the log is refused, naming the entry |

A chunk (`data_chunk.cpp`) is {100 rows, 101 types, 102 one vector per type}. A vector
(`vector.cpp`) may start with 90, its kind: 2 constant (then a flat vector of one value), 3
dictionary (91 a selection of `u32` indexes, 92 the dictionary's size, then a flat vector of it),
4 sequence (91 start, 92 increment, signed varints). A flat vector is {100 has a NULL mask, 101
the mask (`ceil(n / 64) × 8` bytes, bit set when valid), 102 fixed-size values or the strings
(each a varint length then its bytes), 103 a STRUCT's field vectors or an ARRAY's size, 104 a
LIST's element count or an ARRAY's element vector, 105 a LIST's {100 offset, 101 length}
entries, 106 its element vector}. From storage version 69 on, strings are instead 107 the bytes of
text, 108 a `u32` length per string (0 for a NULL) and 109 the strings end to end, and a dropped or
used table is named by a path without the catalog (field 103; a schema's, field 102).

Row ids: a row group's rows take the ids from its start on (0 to the row count less 1 over the
file before storage version 69); added rows take the ids from the table's next one. Setting a cell to NULL writes two UPDATE_TUPLE entries: path `[c]` with
the values, then `[c, 0]`, the column's NULL mask, whose vector's own NULL mask says which rows
become NULL (its BOOLEAN bytes carry nothing; observed with the v1.5.6 shell).

A STRUCT is updated field by field (`struct_column_data.cpp`; observed with the v1.5.6 shell):
path `[c, f + 1]` holds field `f`'s new values, `[c, f + 1, 0]` its NULL mask, `[c, 0]` the
STRUCT's own mask, and a STRUCT field nests further (`[c, 3, 1]`). Within a row the STRUCT's own
mask comes before its fields; setting a STRUCT to NULL writes its mask and every field's mask,
NULL; a field set to NULL has only its mask. BIcraft keeps each row's changes in the log's order
and applies them as the cell is read, to a tree whose NULL STRUCTs keep their fields (a STRUCT is
NULL until its own mask makes it valid). A row whose LIST, ARRAY, MAP or UNION changes, alone or
inside a STRUCT, is logged as a delete and an insert, so a path into one of those is refused by
name.

Replay, as BIcraft does it:

- Only entries followed by a WAL_FLUSH apply. An entry cut short ends the log (a write that never
  finished), and the entries after the last flush are dropped; a checksum that does not match is
  an error.
- DuckDB writes a CHECKPOINT entry when it starts a checkpoint, then a WAL_FLUSH
  (`storage_manager.cpp`, `write_ahead_log.cpp`): the marker may be followed by that flush,
  ending the log, or by an entry cut short, and nothing else. When its pointer is the main header's catalog, the checkpoint finished and the
  log's changes are in the file. Until the 2026-12-17 fix BIcraft refused a marker followed by its
  flush, the form DuckDB writes.
- An identifier that is not the database's is an error. A checkpoint count other than the file's
  is an error, except one less with a finished checkpoint marker.
- Version 3 (an encrypted log) and other versions, and a log without its version entry (written
  before DuckDB 1.1), are refused by name.
- While a checkpoint runs, DuckDB logs new commits to `<database>.wal.checkpoint`, whose version
  entry carries the next checkpoint count, and moves it over the `.wal` when the checkpoint ends.
  A database it stopped in is recovered as DuckDB recovers one opened read-only
  (`wal_replay.cpp`, `ReplayLog`): without a marker in the `.wal`, the `.wal` is replayed and the
  `.wal.checkpoint` ignored (a stop after the two logs were merged leaves no marker); with a
  finished checkpoint's marker, only the `.wal.checkpoint` is replayed; with an unfinished one's,
  the `.wal`, then the `.wal.checkpoint` if the `.wal` ends on the flush after its marker (DuckDB
  goes on only once it has replayed the `.wal` whole). That log must belong to the database, carry the file's
  checkpoint count or the next, and hold no marker. `<database>.wal.recovery` is only a scratch
  copy DuckDB writes while merging the two and recreates each time: it is never read.
  `Database::replay_wal_with_checkpoint` takes both logs, `replay_wal` the `.wal` alone. Tested on
  the logs of checkpoints DuckDB's shell stopped (`PRAGMA debug_checkpoint_abort`) and on a
  `.wal.checkpoint` put together from shell-written entries, since the shell never commits while
  it checkpoints.
- At most 16 M values (`MAX_VALUES`) and 256 MiB of text in all of a log's entries, the row
  groups it names included, and 1 M rows a chunk: past them the log is refused, saying to run
  `CHECKPOINT` first.
- A log refused part way changes nothing: the catalog and the tables' changes are put back.

### ALTER entries

An ALTER_INFO entry carries the statement, not its result: DuckDB runs it again when it replays
the log (`wal_replay.cpp`). The statement (`serialize_parse_info.cpp`) is {100 its class, 200
the kind of object (`alter_info.hpp`: 1 table, 2 view, 3 sequence, 4 ownership, 5 and 6
functions, 7 a comment, 8 a column comment, 9 the database), 201 catalog, 202 schema, 203 name,
204 if it may be missing, 205 internal, 300 the kind of change, then its fields from 400}. ADD
PRIMARY KEY is followed by the index's storage. Within a transaction DuckDB logs the catalog
changes first, then a USE_TABLE with the table's new name and the rows in their final columns
(observed with the v1.5.6 shell).

| Table change (`alter_table_info.hpp`) | Fields | What BIcraft does |
|---|---|---|
| 1 RENAME COLUMN | 400 old name, 401 new | renames it |
| 2 RENAME TO (and a view's 1) | 400 new name | renames the table or view |
| 3 ADD COLUMN | 400 the column as in the catalog, 401 if not exists | appends it; the rows already there and those the log added before take its default |
| 4 DROP COLUMN | 400 name, 401 if exists, 402 cascade | removes it, its values in the added rows and its updates |
| 5 ALTER COLUMN TYPE | 400 name, 401 the type, 402 the conversion | converts the file's values when they are read, and the added rows and updates at once |
| 6, 8, 9, 7, 10 to 13, 17, 18 | defaults, NOT NULL, constraints, comments, partitioning, sorting, table options | skipped: they change no row BIcraft reads |
| 14 to 16 | ADD, DROP, RENAME FIELD of a STRUCT column | the log is refused, naming the change |

Kinds 3 to 9 of object are skipped. A default is an expression: a constant (class 7, 200 the
value {100 type, 101 is NULL, 102 the value}) or a cast (class 3, type 12, 200 the child, 201 the
type) of one. Without USING, ALTER COLUMN TYPE writes a cast of the column itself (a column
reference, class 4, 200 its name).

BIcraft refuses by name: a generated column added or retyped, a default that is not a constant,
a conversion with USING, and any type change but these, whose values BIcraft computes as DuckDB's
casts do: integers to wider or other integers, FLOAT, DOUBLE, DECIMAL, BOOLEAN (zero is false) or VARCHAR;
BOOLEAN to integers or VARCHAR (`true`, `false`); FLOAT to DOUBLE; DECIMAL to a DECIMAL of at
least its scale, or to DOUBLE up to 15 digits. A value out of the new type's range is an error, as it is in DuckDB. In the
walschema fixture BIcraft reads what DuckDB reads (3,006 rows, sum(i) 4,516,520).

## Checked against DuckDB

On 2026-12-23 every cell of files written by the released command-line shells was compared with
what the same shell answers: 44 column types (each with varied values, NULLs, runs, one value, NULL
alone and a half of NULLs), 130,000 rows a table, by v0.9.2, v0.10.3, v1.0.0, v1.1.3, v1.2.2, v1.3.2,
v1.4.4, v1.5.6 and v2.0.1 with their defaults; and by v1.5.6 and v2.0.1 with 20,000 rows in each
`STORAGE_VERSION`, in 16 KiB blocks and with each compression forced (uncompressed, rle,
bitpacking, dictionary, fsst, alp, alprd, zstd, roaring, dict_fsst). FLOAT and DOUBLE compare bit
for bit. Before that day every file of DuckDB 2.0 was refused; no other difference was found.
GEOMETRY, VARIANT and generated columns were not part of it (each has its own check above).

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
  reads one (the file roots, a relative path from the first root, the refresh
  stamps, the privacy firewall and Data source settings as a `file` source), of any size: the byte cap of text sources is not a database's. Any other driver or a
  DSN stays an external source, never run. The `.wal` next to the file is read under the same roots and held whole, within the memory a load may take, as part of the database's source, not a second one: the privacy firewall
  and Data source settings see the database file only. It is replayed with the `.wal.checkpoint` of an interrupted checkpoint, read the same way;
  both are stamped even when missing, so one that appears later refreshes the query. A log BIcraft does not replay is a `DataSource.Error`
  naming it and saying to run `CHECKPOINT`; a damaged one a `DataFormat.Error`.
- With `HierarchicalNavigation=true` the navigation goes database (`Kind` "Database", named by
  the file's stem, as DuckDB names an attached file), its schemas ("Schema"), then each schema's
  tables ("Table") then views ("View"), every level with `Name`, `Data` and `Kind` (the item level
  also `Schema` and `Item`). Without it, one table of every table and view with `Name`, `Data`,
  `Schema`, `Item`, `Kind`. `CreateNavigationProperties` is accepted; other options are refused.
  Each table's `Data` is read the first time it is used.
- A view's `Data` runs the statement DuckDB recorded for it with BIcraft's SQL subset
  ([local-sql.md](local-sql.md): joins, filters, grouping, ordering, `UNION ALL`, DuckDB's types,
  casts and NULL order), its columns named as DuckDB recorded them; an unqualified name in it is
  looked up in the view's schema, then `main`. DuckDB records the statement as typed, with the
  name the file was attached as: a name with its database (`wh.main.t`, `wh.t`) is this file's when
  the database is the file's own name or one its views were created under, and any other database
  is refused rather than read from this file. A view outside the subset is listed and its `Data`
  is an error naming the construct.
- `Odbc.Query` runs one statement of the same subset (names may be quoted; `main` by default);
  a statement outside it is refused as unsupported, naming the construct.
- Nested values load as M lists and records (MAP entries as `[Key, Value]` records), so
  `Table.ExpandListColumn` and `Table.ExpandRecordColumn` work on them. This is BIcraft's choice:
  ODBC has no nested types, Learn's ODBC page does not say how Power Query shows them, and what
  DuckDB's ODBC driver hands Desktop for them (possibly their text form) was not observed.
- Get data's *DuckDB database* entry and `source.navigate {kind: duckdb}` (`.duckdb`, `.ddb`, or
  the kind for another extension such as `.db`, which alone reads as SQLite) list every schema's
  tables and views with the query above; an item whose name another schema also has is named
  `schema.name`. No type step: the file types its columns.

The Navigator's shape and the M follow Learn's ODBC page; they were not compared with Desktop
(no DuckDB ODBC driver installed).

## Limits

- Storage versions 64 to 69; write-ahead logs of version 2 (DuckDB 1.1 to 2.0) without the ALTER
  changes listed as refused in [ALTER entries](#alter-entries) or an update path into a LIST,
  ARRAY, MAP or UNION (which DuckDB does not write); no encrypted files or logs.
- Compression PFOR_DELTA (which no DuckDB release writes) and unknown ids are refused by name when a column read
  needs them; the table's other columns still read through the reader's API, but an M table needs all of its
  readable columns.
- At most 16 M row groups per table and 1 M rows per row group (`MAX_ROW_GROUP_ROWS`); at most
  16 M values per column and row group, a nested column's elements and fields included
  (`MAX_VALUES`); decoded text at most 256 MiB per column and row group; overflow strings, metadata chains and dictionary
  reads are bounded by the file's size and checked for loops.
- Every block's checksum is checked when the block is read; a damaged or cut file is an error,
  never a crash (fuzz targets `duckdb_database` and `duckdb_wal` and their smoke tests,
  [checks.md](../dev/checks.md#fuzzing)).
