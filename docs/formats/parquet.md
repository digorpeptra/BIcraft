# Parquet files (`Parquet.Document`, `crates/parquet`)

Status (G21, 2026-12-02; large files G135, 2026-12-03): `Parquet.Document` runs over `bicraft-parquet`, BIcraft's reader of
the flat subset described below. What it refuses is listed under *Refused*; nothing here has
been compared with Desktop yet (no Desktop round read a Parquet file).

**Sources.** The Apache Parquet format specification (parquet.apache.org, *File Format*,
*Encodings*, *Logical Types*, *Compression*; the Thrift definitions of `parquet.thrift` in
apache/parquet-format), the Apache Thrift *compact protocol* specification
(apache/thrift, `doc/specs/thrift-compact-protocol.md`), Google's Snappy *format description*
(google/snappy, `format_description.txt`), the LZ4 *block format* description (lz4/lz4,
`doc/lz4_Block_format.md`). Microsoft Learn: the Power Query *Parquet* connector page (local
files, Azure Blob Storage and Azure Data Lake Storage Gen2; a streamed binary may need
`Binary.Buffer`). Learn's M function reference has no `Parquet.Document` page (checked
2026-12-02): it documents neither the options nor the M types of the columns, so the type table
below is BIcraft's own choice, not yet compared with Desktop.

## Reader choice

The `parquet` crate of apache/arrow-rs (60.2, Apache-2.0) was checked with its arrow and async
features off and the snappy, lz4, zstd and gzip codecs on. Its tree brings back `chrono`
(a mandatory dependency, removed from BIcraft's tree by M11.43 as unmaintained), compiles zstd's
C sources (`zstd-sys`) and `ahash`/`const-random`. BIcraft therefore reads the flat subset of the
format itself, from the specification, in a new layer-0 crate `bicraft-parquet` (no async, no
C, builds for wasm32), with every size from the file capped:

- **Footer and metadata:** the trailing `PAR1` magic and 4-byte metadata length; `FileMetaData`,
  `SchemaElement`, `RowGroup`, `ColumnChunk`, `ColumnMetaData`, `PageHeader` and its data,
  dictionary and v2 headers decoded from the Thrift compact protocol by a bounded reader (nesting
  depth 64, every list and map size checked against the bytes left before allocating, metadata
  at most 64 MiB; unknown fields skipped).
- **Pages:** data pages v1 and v2, dictionary pages; index pages skipped.
- **Encodings:** `PLAIN`, `PLAIN_DICTIONARY` and `RLE_DICTIONARY`, `RLE` (definition levels and
  booleans), `DELTA_BINARY_PACKED`, `DELTA_LENGTH_BYTE_ARRAY`, `DELTA_BYTE_ARRAY`,
  `BYTE_STREAM_SPLIT`. The deprecated `BIT_PACKED` level encoding is refused.
- **Codecs:** uncompressed, Snappy (own decoder), GZIP (flate2, already in the tree), ZSTD
  (`ruzstd`, MIT, pure Rust), LZ4_RAW and Hadoop-framed LZ4 (own block decoder). LZO and Brotli
  are refused with a clear error. Every page's decompressed size is checked against its header
  and a cap before allocating.
- **Schema:** flat columns (required or optional leaves of the root). A nested group or a
  repeated field is refused with an error naming the column.

## Types (BIcraft's mapping, to compare with Desktop)

| Parquet physical type | Logical or converted type | M type |
|---|---|---|
| BOOLEAN | — | `type logical` |
| INT32 | none, `INT(32, true)` | `Int32.Type` |
| INT32 | `INT(8/16, true)` | `Int8.Type` / `Int16.Type` |
| INT32 | `INT(8, false)` | `Byte.Type` |
| INT32 | `INT(16/32, false)` | `Int64.Type` |
| INT64 | none, `INT(64, true)` | `Int64.Type` |
| INT64 | `INT(64, false)` | `Decimal.Type` (exact) |
| FLOAT | — | `Single.Type` |
| DOUBLE | — | `Double.Type` |
| INT32, INT64, FIXED_LEN_BYTE_ARRAY, BYTE_ARRAY | `DECIMAL(p, s)` | `Decimal.Type` (exact when it fits 28 digits, else the double) |
| INT32 | `DATE` | `type date` |
| INT32, INT64 | `TIME(unit, utc)` | `type time` |
| INT64 | `TIMESTAMP(unit, isAdjustedToUTC = false)` | `type datetime` |
| INT64 | `TIMESTAMP(unit, isAdjustedToUTC = true)` | `type datetimezone` (offset +00:00) |
| INT96 | legacy timestamp (Julian day, nanoseconds) | `type datetime` |
| BYTE_ARRAY | `STRING`/`UTF8`, `ENUM`, `JSON` | `type text` |
| BYTE_ARRAY | none, `BSON` | `type binary` |
| FIXED_LEN_BYTE_ARRAY | `UUID` | `type text` (8-4-4-4-12 hexadecimal) |
| FIXED_LEN_BYTE_ARRAY | none | `type binary` |
| any | `UNKNOWN` (always null) | `type any` |
| any optional | a null (definition level below the maximum) | `null` |

The legacy converted types map as their logical equivalents (`UTF8`, `INT_8` … `UINT_64`,
`DECIMAL` with the element's scale, `DATE`, `TIME_MILLIS`/`_MICROS`, and `TIMESTAMP_MILLIS`/`_MICROS`,
which the specification defines as adjusted to UTC). A logical type takes precedence over a
converted one; a type on a physical type that cannot hold it is a malformed file.

BIcraft's date and time values hold milliseconds, so microsecond and nanosecond times and
timestamps are truncated to the millisecond.
A date or timestamp outside years 1–9999 becomes an error in its cell; a time of day outside
0–24 h makes the file malformed.

## M behaviour

- `Parquet.Document(binary [, options])`: a table of the file's columns in schema order, typed as
  above. Options: `null` or a record; Learn documents none, so any field is refused rather than
  ignored (an unsupported-source error).
- Errors: a damaged file is a catchable `DataFormat.Error` (`try` sees it); a refused feature
  (below) is an unsupported-source error naming the column; a read over the evaluator's caps
  (`bicraft_data::Limits`: rows and cells kept, columns, a cell's bytes, a page at most
  `max_bytes`, the text and binary values kept at most four times `max_bytes` in all) stops the
  evaluation. The file's own size is not capped (see *Large files*).
- Get data: a Parquet entry beside JSON (`source.navigate {kind: parquet}`, also chosen by the
  `.parquet` extension) lists the file as one item whose query is
  `Parquet.Document(File.Contents(path))`, with no type step (the file types its columns).
- Folding: none (a file).

## Large files

Since 2026-12-03 (G135, G136) a Parquet file is never read whole into memory:

- **By range.** `File.Contents` gives a binary that is read only when its bytes are used. When
  `Parquet.Document` gets such a binary (or a `Folder.Files` item), it reads the footer from the
  end of the file, then each column chunk it needs by its offset and length, one at a time
  (`bicraft_parquet::Reader` over a `FileSource`); a column chunk is at most 1 GiB
  (`Caps::max_chunk_bytes`). A binary already in memory is read the same way from memory.
- **Caps on what is kept.** The rows and cells kept are capped (`max_rows`, `max_cells`), and
  the text and binary values kept, not the file's bytes: a 288 MB file of 10 M rows loads.
- **First rows.** Under `Table.FirstN` (the editor's preview, the Navigator's listing; data-
  sources.md, *First rows only*) only the first row groups are read, and in the last one the
  pages after the rows wanted are not decoded.
- **Fast path** (`crates/data/src/m/fastparquet.rs`). A query that is `Parquet.Document` of a
  file not read yet (the Navigator's query, through `let` steps or nested) is loaded without an
  M row per record: each row group's columns are converted straight into the loaded columns,
  with the same conversions as `Parquet.Document` and the load. A refresh hands each row group
  to its sink and drops it; the full column profile (`query.profile {full: true}`) counts each
  row group as it comes. Anything else (a step after the source, a value the evaluator would
  raise on, strict errors) runs through the evaluator as before.

## Refused

- Nested groups, `LIST` and `MAP` annotations, repeated fields (the error names the column).
- LZO and Brotli pages, the deprecated `BIT_PACKED` level encoding, `FLOAT16` and `INTERVAL`
  values, logical types the specification added after this reader.
- Encrypted files (`PARE` footer) and column chunks stored in another file (`file_path`).

## Not yet

- No column pruning under `Table.SelectColumns`, no type step on the fast path (a query with a
  step after `Parquet.Document` is evaluated with an M row per record, under the caps).
- Folders: no combine of a folder's `.parquet` files in Get data (`Table.Combine` over
  `Parquet.Document(_)` written by hand runs).
- `Parquet.Metadata` stays named and type-checked only.
- The type mapping, the error texts and the options are BIcraft's; a Desktop round should
  compare them.

## Tests

`crates/parquet/src/write.rs` is BIcraft's own small writer of the same subset, used only to
make test files: every type, encoding, codec and page version read back to the same document
(`crates/parquet/src/tests.rs`), the hostile-input sweep (`crates/parquet/tests/fuzz_smoke.rs`)
and the `parquet_read` fuzz target ([fuzzing.md](../fuzzing.md)); the M side in
`crates/data/src/m/tests_parquet.rs`. No third-party Parquet file is in the repository.
