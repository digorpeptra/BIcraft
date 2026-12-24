# Parquet files (`Parquet.Document`, `Parquet.Metadata`, `crates/parquet`)

Status (G21, 2026-12-02; large files G135, 2026-12-03): `Parquet.Document` runs over `bicraft-parquet`, BIcraft's reader of
the flat subset described below. What it refuses is listed under *Refused*; `Parquet.Metadata` (G108,
2026-12-12) gives the footer's metadata (*Metadata*); nothing here has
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
Nor has it a `Parquet.Metadata` page (checked 2026-12-12: no page, and the *Accessing data*
function list does not name it): Desktop's library gives only its arity (one argument,
`m_signatures.json`), so the record's shape below follows the specification's `FileMetaData`.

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
  and a cap before allocating, and so is the number of values a page says it holds: a dictionary of values
  without bytes (`FIXED_LEN_BYTE_ARRAY` of length 0) holds one at most.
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
A date or timestamp outside years 1–9999, however far (DuckDB writes `infinity` as the largest
timestamp), becomes an error in its cell; a time of day outside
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

## Metadata

`Parquet.Metadata(binary)` reads only the footer (`bicraft_parquet::metadata`), so a file whose
columns `Parquet.Document` refuses (nested groups, repeated fields) still gives its metadata; a
damaged footer is a catchable `DataFormat.Error`, an encrypted one an unsupported-source error.
No Microsoft source names a field, so every name is the specification's (`FileMetaData` and its
parts in `parquet.thrift`), our choice:

| Field | Value |
|---|---|
| `version` | number |
| `schema` | table of the schema's elements, depth first, the root first: `name`, `type` (null for a group), `type_length`, `repetition_type`, `num_children`, `converted_type`, `scale`, `precision`, `logical_type` |
| `num_rows` | number |
| `row_groups` | table: `columns` (a table of the group's column chunks: `file_path`, `type`, `encodings` and `path_in_schema` as lists of text, `codec`, `num_values`, `total_uncompressed_size`, `total_compressed_size`, `data_page_offset`, `dictionary_page_offset`), `total_byte_size`, `num_rows` |
| `key_value_metadata` | table `key`, `value` (null for a key without a value) |
| `created_by` | text, or null |

An absent optional field is null. Enumerations are the specification's names (`INT64`,
`OPTIONAL`, `UTF8`, `SNAPPY`, `PLAIN`); a value it does not name is its number as text. The
`LogicalType` union is a record of its one member, whose value holds the member's fields
(`[STRING = []]`, `[DECIMAL = [scale = 2, precision = 9]]`,
`[TIMESTAMP = [isAdjustedToUTC = true, unit = "MILLIS"]]`): the `TimeUnit` union is given by its
member's name. Fields the reader skips (statistics, page indexes, sort orders, column orders,
encryption, bloom filters) are not given. Not compared with Desktop.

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
  pages after the rows wanted are not decoded, nor the rest of the page that holds the last of them.
- **Fast path** (`crates/data/src/m/fastparquet.rs`). A query that is `Parquet.Document` of a
  file not read yet (the Navigator's query, through `let` steps or nested), with or without one
  `Table.TransformColumnTypes` step, is loaded without an M row per record. Each column chunk is
  decoded straight into typed buffers (`bicraft_parquet::Reader::read_group_typed`): integers,
  doubles, dates, decimals, bytes and the like, with a validity mask; text is a dictionary
  decoded once and one code per row when the chunk has a dictionary page, or the rows' bytes in
  one buffer with the start of each. A dictionary of numbers or dates is converted once, and a
  page's indices are unpacked eight at a time, each entry put straight into the column; plain
  numbers are copied as they are. A page is decompressed into memory a former page used, and a
  row group's columns are taken by the threads one after the other, the largest first, since
  touching new memory costs about as much as decoding into it. The columns are decoded, and
  then converted, each on a thread of its own, a text column loaded straight (declared text, no type step) row range by
  row range on several threads; when a group's columns leave cores free, two row groups (up to
  five for a refresh's packed chunks, below) are decoded, converted and built into the chunk the
  sink takes at once, each from its own handle on the file, and at most one row group per worker
  and the one handed over are held (two without a sink, which keeps the rows). The conversions are
  `Parquet.Document`'s and the load's; a plain integer, double, text, date or currency skips the
  M value. The values come back in the file's order whatever order the threads finish in. A
  refresh hands each row group to its sink and drops it; the full column profile
  (`query.profile {full: true}`) counts each row group as it comes. A file with a column a type step
  makes `type any` is evaluated whole instead: the type of such a column comes from all its values
  (G285). Anything else (a step after
  the source, a value the evaluator would raise on, strict errors, a type step with facets)
  runs through the evaluator as before.
- **Packed chunks** (G136, `bicraft_data::m::load_m_chunks`, what a refresh calls). The chunk a
  worker hands the refresh holds a column packed when every row of the row group loads straight:
  a text column read as a dictionary as its distinct values and one code per row
  (`bicraft_vertipaq::CodedColumn`, built from the dictionary with each entry looked up once),
  and whole numbers, doubles, dates and a currency's exact ten-thousandths as one machine number
  per row with a blank flag, or, since 2026-12-23, as their distinct values and codes too while
  every page of the chunk gives indices into a dictionary of at most one entry for 32 rows
  (`Reader::read_group_coded`; a chunk whose writer goes on with plain pages has one number per
  row); any other column is one cell per row as before. The refresh maps a
  chunk onto the model's columns with `bicraft_data::conform_chunk` (`conform`'s rules, a coded
  column converted by its distinct values and an error named at the first row holding the value)
  and appends each column to its coded column on a thread of its own. `load_m_chunked` and the
  profile take one cell per row, as before.

## Nested columns

`Parquet.Document` stays flat. A second reader, `bicraft_parquet::nested` (2026-12-23, G108), reads
groups, lists and maps for the checkpoints of a Delta table's log ([data-sources.md](data-sources.md),
*Delta Lake tables*), from the format's *Nested Encoding* page
(<https://parquet.apache.org/docs/file-format/nestedencoding/>, definition and repetition levels):
the caller names the leaves it wants, only those are decoded, and each row comes back as a tree of
groups, lists and values. Same pages, encodings, codecs and caps as the flat reader; the values and
nulls of all leaves count against `Caps::max_cells`; groups nest at most 32 deep; leaves of one
group whose levels disagree make the file malformed. `write_nested` is its tests' writer.

## Refused

- In `Parquet.Document`: nested groups, `LIST` and `MAP` annotations, repeated fields (the error
  names the column).
- LZO and Brotli pages, the deprecated `BIT_PACKED` level encoding, `FLOAT16` and `INTERVAL`
  values, logical types the specification added after this reader.
- Encrypted files (`PARE` footer) and column chunks stored in another file (`file_path`).

## Not yet

- Pages of `DELTA_BINARY_PACKED`, `BYTE_STREAM_SPLIT` and `BOOLEAN` values go through a vector of
  physical values, then the column's.
- The fast path decodes every column: no column pruning (`Table.SelectColumns` is a step after
  the source, so such a query is evaluated with an M row per record, under the caps).
- Plain-encoded text reaches a refresh one cell per row (only a dictionary-encoded column is
  handed over as its distinct values and codes), and so does every column of a load that is not
  a refresh (`load_m_chunked`, the column profile, the editor).
- Folders: no combine of a folder's `.parquet` files in Get data (`Table.Combine` over
  `Parquet.Document(_)` written by hand runs).
- The type mapping, the error texts and the options are BIcraft's; a Desktop round should
  compare them.

## Tests

`crates/parquet/src/write.rs` is BIcraft's own small writer of the same subset, used only to
make test files: every type, encoding, codec and page version read back to the same document
(`crates/parquet/src/tests.rs`) and to the same typed buffers as the `Value` decode
(`every_encoding_codec_and_page_version_decodes_to_the_same_typed_columns`), the hostile-input
sweep (`crates/parquet/tests/fuzz_smoke.rs`)
and the `parquet_read` fuzz target ([fuzzing.md](../fuzzing.md)); the M side in
`crates/data/src/m/tests_parquet.rs`, `Parquet.Metadata` in `crates/data/src/m/tests_library_lot8.rs`, the fast path's values against the evaluator's and its row
order across row groups in `crates/data/src/m/tests_large.rs`. No third-party Parquet file is in
the repository.
