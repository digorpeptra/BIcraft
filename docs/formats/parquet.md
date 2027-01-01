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
- **Codecs:** uncompressed, Snappy (own decoder), GZIP and ZSTD (own decoders,
  `flate2` and `ruzstd` for what they leave; *Large files*), LZ4_RAW and Hadoop-framed LZ4 (own block decoder), Brotli
  (`brotli-decompressor`). LZO is refused with a clear error. Every page's decompressed size is checked against its header
  and a cap before allocating, and so is the number of values a page says it holds: a dictionary of values
  without bytes (`FIXED_LEN_BYTE_ARRAY` of length 0) holds one at most.
- **Schema:** flat columns (required or optional leaves of the root) by the fast reader; nested groups and
  repeated fields by the second one (*Nested columns*, below).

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

Times and timestamps are read to 100 ns, the digits M has: a nanosecond is cut to them. A model's
column holds milliseconds, so a load cuts them there.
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
  decoded once, its entries in one buffer, and one code per row when the chunk has a dictionary page
  (the values of plain pages after it, as writers go on once a dictionary is full, are entries of their
  own), or the rows' bytes in one buffer with the start of each. A dictionary of numbers or dates is converted once, and a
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
  M value. The values come back in the file's order whatever order the threads finish in (how the
  work is shared out changed on 2026-12-24: next entry). A
  refresh hands each row group to its sink and drops it; the full column profile
  (`query.profile {full: true}`) counts each row group as it comes. A file with a column a type step
  makes `type any` is evaluated whole instead: the type of such a column comes from all its values
  (G285). Anything else (a step after
  the source, a value the evaluator would raise on, strict errors, a type step with facets)
  runs through the evaluator as before.
- **Shared out by ranges of rows** (2026-12-24, G724, `crates/data/src/m/parquetwork.rs`). A row group
  under 1 MiB once decompressed is one piece of work. Of a larger one each column is opened by a thread
  (`Reader::open_column`: the page headers, 4 KiB read at the start of each page, and the dictionary);
  its rows are then cut where the pages of its largest column start (`cuts`; fewer cuts when the
  pages of the other columns would be decompressed twice for more than an eighth of the bytes), and
  each range of each column is read, decoded and converted by whatever thread is free
  (`Reader::read_piece`). So one long column of texts keeps no core waiting, and a column's bytes
  are never held whole. The sink gets one chunk per range. Two row groups may be held at once, more
  while they are under 64 MiB in all. Text entries of a dictionary are shared by the ranges, each
  keeping those its rows use; a range whose rows mostly have a text of their own keeps the decoded
  buffer itself, with the hash of each text (`TextRows::of_buffer`).
- **Kept as the file has them** (2026-12-28, G927; [memory-and-files.md](../dev/memory-and-files.md#columns-of-an-import-made-ready-when-they-are-read)). An import asks for its rows to be kept
  rather than coded (`SourceOptions::later`). A plain page of texts of 128 KB or more once decompressed is then a buffer of the column
  (`TextValues::Pages`), nothing copied and nothing hashed; shorter pages, or those cut between two ranges, are copied one after the other. A
  chunk whose writer gave its dictionary up (dictionary pages first, plain ones after: `dictionary_given_up`, seen in the encodings of its pages)
  has mostly texts of their own, so the rows before the change of encoding are spread as texts and not looked up. Truth values are read
  eight at a time, and runs of one index fill their rows at once.
- **One pass over a page's texts** (2026-12-28, G927; `page_marks`, `crates/vertipaq/src/utf8.rs`). Once a page kept as it is has its lengths read, each is made four spaces, and the page is
  looked at once, while it is in the processor's cache, by blocks of 64 bytes: whether some character is beyond ASCII, whether one may be lost when it is stored, whether the bytes are UTF-8 (table 3-7 of the Unicode Standard: where a
  first byte asks for others and nowhere else, then the few second bytes that are refused). These are the same steps for every byte, which the compiler turns into vectors; the standard library goes a byte at a time around each accent. The
  bytes stay bytes (`Utf8`) and are made a `String` when the column is made ready. A page that is not UTF-8 goes to the path that replaces what is not. The entries of a dictionary of texts are hashed when somebody tells them apart.
- **Snappy** (2026-12-28, G927). Where the next element starts is told by the tag alone and no longer by the table of lengths, which it waited for, and a copy of at most eight bytes from nearby, what most copies in pages of
  numbers are, is one word. An element takes some 6.7 cycles instead of 8.2 on pages of numbers.
- **Numbers from the page to the few bytes they are kept in** (2026-12-28, G927; `crates/parquet/src/few.rs`, `Reader::keep_few`). A load whose columns may never be read is given whole numbers, days, exact decimals of at most four decimals,
  moments of whole seconds and doubles that are a whole number of a hundredth, a ten-thousandth, a millionth or a power of two of one, each as what it is over the least, in one, two or four bytes. A page goes there by blocks of 1,024 values that stay in the
  nearest cache; no vector of eight bytes a row, or sixteen for a decimal, is written between. The bytes a number takes are those the ones before it needed: with a farther one, those before are moved or widened, a few times at most. A value that does not
  go so gives every one back as it was, to the bit, and the column goes on as before. Entries of a dictionary too large for codes are made so once, and each row reads one.
- **Codes in few bytes** (2026-12-28, G927). Rows given by a small dictionary, texts too (`TextValues::Few`), have codes of one, two or four bytes from the page on. Most writers put the entries in the order the rows first have them: the code is
  then the index plus one, by blocks, and no table is looked at; another order is noticed and looked up.
- **Rows before those wanted are passed over by place** in plain pages and in pages of indices, where the page was decoded from its start. While enough columns of other row groups are left for the threads, a row group is not cut into ranges at all, unless one
  of its columns is so long that the thread reading it would end after the others, or that the table that tells
  its texts apart would leave the processor's cache (texts of over 2 MB).
- **Snappy through windows** (2026-12-28, G927). Elements are read through 4 KB of the page and written through its last 64 KB and the next 64, arrays of a length the compiler knows: no word is checked to be inside by itself. On thirteen pages of numbers, ids and texts, 1.3 times as
  fast. Tried and left out: a literal and the copy after it read as one (slower), two pages decompressed by turns on one thread (level).
- **Nearer the pages** (2026-12-24, G774). Texts of `PLAIN` pages whose rows mostly have their own stay as the
  page has them, each after the four bytes of its length (`TextValues::Pages`, `TextRows::of_pages`): a page is
  copied once. Those four bytes are made ASCII, so that one check says whether the whole buffer is UTF-8. A page two ranges share is decompressed once: the range
  that ends in it leaves its bytes to the next one (a page of version 1; the levels of version 2 are outside
  the compressed part). Packed codes are read 256 at a time by a loop for each width, a dictionary's codes looked
  up, spread over the blank rows and checked by blocks. Row groups under 8 MiB are each read whole by a thread
  while there are two or more left for each. Short Snappy and LZ4 copies are made as one or two whole words, with no
  loop over their length.
- **The rows' values numbered together** (2026-12-25, G774, `crates/vertipaq/src/growing.rs`). A refresh, and a
  file asked before it is loaded, keep each column as its distinct values and a code a row. While the values are few
  each row is looked up as it comes. Past 131,072 distinct values, the rows of a column of texts, and those of a
  column of numbers half of which are still new, wait as they were decoded (`GrowingColumn`). They are numbered
  together at the end, or once a quarter of the memory limit waits (4 GiB without one): blocks of 65,536 values
  are shared out by hash into at most 1,024 parts, each part finds the first row of each of its values in an index
  that fits a core's cache, and the codes follow from the order of those first rows. The threads share every step
  but the last copy; the column is the same, code for code, as when each row is looked up in turn. A text found by its 64-bit
  hash is compared with the one it is said to be, and the column goes back to looking each up when two differ. Numbers
  that only grow are not looked for. Whole numbers and fixed decimals near one another (16 places at most for each
  value and row to come) are found each at its own place in a table, with no hash (`NearIndex`). Files of other
  formats and connectors whose rows come in chunks take the same path.
- **Texts met again on plain pages** (2026-12-25, G774). A writer whose dictionary is full writes the texts that follow
  on plain pages, repeated ones too. The thread that decodes a range keeps each text once when half of them or
  more are met again (`TextRows::shared`), told by counting their tags.
- **Texts with a value for each row** (2026-12-25, G806). DuckDB writes a million texts as one page. When a range is
  one such page, the page decompressed is the column's buffer itself (`Target::take_page`): it is not copied, and what
  comes before its first text (the levels) is made zero. The thread that decodes it makes a tag of each text,
  the same for two texts that differ by the case of ASCII letters alone, and notes whether some text is beyond ASCII or
  may lose a character when it is stored (`tag_and_marks`, `crates/vertipaq/src/coded.rs`). These texts wait from the
  first chunk on. At the end their tags are shared out and compared (`all_apart`, `textpool.rs`): when no two texts
  are the same but for the case of their letters, the codes are the rows' own order and no text is hashed, looked up or copied. Only
  texts of equal tags are read. Else the rows are numbered together as above, and the texts new to the column are
  copied out of their buffers, or left there when one in 64 or fewer is left out.
- **Only the columns kept** (2026-12-24, G724). `Table.SelectColumns` and `Table.RemoveColumns`, before or
  after the type step, take the fast path: the other columns are not read. Files put together by
  `Table.Combine` are read in their order, small ones side by side ([data-sources.md](data-sources.md#fast-csv-loading)).
- **Steps on whole columns** (2026-12-25, G829). `Table.RenameColumns` and `Table.ReorderColumns` take the fast path
  too, and any number of the five steps that only choose, order, rename or type columns, in any order
  (`Shaping`, `crates/data/src/m/fastload.rs`): the names are worked out before the file is read, so none of them
  costs a row. Left to the evaluator: a column that is not there or named twice, a missing-field argument, two
  columns of one name, a column given two types, and types read in two languages.
- **Decoders** (2026-12-24, G724). `DELTA_BINARY_PACKED`, `BYTE_STREAM_SPLIT`, `DELTA_LENGTH_BYTE_ARRAY`
  and `DELTA_BYTE_ARRAY` pages go straight into the column, definition levels are kept as one bit a row,
  and a dictionary is read from its page without a buffer per entry. GZIP (RFC 1951, 1952) and ZSTD
  (RFC 8878) pages are decompressed by `inflate.rs` and `zstd.rs`, written from the RFCs, into a buffer
  of the size the page header says; what is not one sound member or frame of that size goes to
  `flate2` or `ruzstd`, whose answer or error counts. Neither checks a ZSTD checksum.
- **Type steps** (2026-12-24, G262). A `Table.TransformColumnTypes` step that names the type the file
  gives, as Power Query's detected types do, or `type datetime` for a date, loads as no step does
  (`loads_alike`). Whole numbers to numbers or currencies, doubles that are amounts of at most four
  decimals and 15 digits to currencies, and timestamps without an offset to dates are converted where
  they are read. An entry of a dictionary is converted once by the evaluator's conversion, any other
  value for each row; the columns are packed all the same.
- **Packed chunks** (G136, `bicraft_data::m::load_m_chunks`, what a refresh calls). The chunk a
  worker hands the refresh holds a column packed when every row of the row group loads straight:
  texts as [data-sources.md](data-sources.md#fast-csv-loading) says of a CSV file's, truth values as
  distinct values and codes, and whole numbers, doubles, dates, times, timestamps (texts, times,
  timestamps and truth values since 2026-12-24) and a currency's exact ten-thousandths as one machine number
  per row with a blank flag, or, since 2026-12-23, as their distinct values and codes too while
  every page of the chunk gives indices into a dictionary of at most one entry for four rows (32 before 2026-12-27, G927)
  (`Reader::read_piece`; a chunk whose writer goes on with plain pages has one number per
  row). Since 2026-12-24 (G262) texts without a dictionary, or whose dictionary was full halfway, as
  writers leave a column of many texts, come as texts coded by the thread that decodes them
  (`TextRows`: the dictionary's in one buffer, the plain pages' read where they are), truth values as codes, and times and
  timestamps as numbers. A type step that names the types the file already gives, as detected
  types do, loads as no step does; whole numbers and doubles made numbers or currencies, and
  moments made dates, are converted where they are read, an entry of a dictionary once; so is, since 2026-12-31, nearly every
  change between numbers, truth values, dates, moments and texts (`crates/data/src/m/fastcell.rs`). An error, a rounding too
  near to a half to call and what is left are the evaluator's, value by value, and packed too; any other column is one cell per row as before. The refresh maps a
  chunk onto the model's columns with `bicraft_data::conform_chunk` (`conform`'s rules, a coded
  column converted by its distinct values and an error named at the first row holding the value)
  and appends each column to its coded column on a thread of its own. `load_m_chunked` and the
  profile take one cell per row, as before.

## Nested columns

`Parquet.Document` gives nested groups, lists and maps as records and lists (2026-12-24, G578); a load leaves these
columns out unless a step expands them. They come from a second reader, `bicraft_parquet::nested` (2026-12-23, G108), first written
for the checkpoints of a Delta table's log ([data-sources.md](data-sources.md),
*Delta Lake tables*), from the format's *Nested Encoding* page
(<https://parquet.apache.org/docs/file-format/nestedencoding/>, definition and repetition levels):
the caller names the leaves it wants, only those are decoded, and each row comes back as a tree of
groups, lists and values. Same pages, encodings, codecs and caps as the flat reader; the values and
nulls of all leaves count against `Caps::max_cells`; groups nest at most 32 deep; leaves of one
group whose levels disagree make the file malformed. `write_nested` is its tests' writer.

A logical type this reader does not know, or on a physical type that cannot hold it, is ignored: the column has its
physical type (`LogicalTypes.md`, *Unsupported Logical Types*).

## Refused

- LZO pages, the deprecated `BIT_PACKED` level encoding and `INTERVAL`
  values.
- Encrypted files (`PARE` footer) and column chunks stored in another file (`file_path`).

## Not yet

- `BOOLEAN` values, times and decimals by their differences, and decimals whose bytes are apart go through a
  vector of physical values, then the column's.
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
and the `parquet_read` fuzz target ([checks.md](../dev/checks.md#fuzzing)); the M side in
`crates/data/src/m/tests_parquet.rs`, `Parquet.Metadata` in `crates/data/src/m/tests_library_lot8.rs`, the fast path's values against the evaluator's and its row
order across row groups in `crates/data/src/m/tests_large.rs`. No third-party Parquet file is in
the repository.
