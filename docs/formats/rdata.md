# R data files (`RData.FromBinary`, `crates/rdata`)

Status (G108, 2026-12-13): `RData.FromBinary` runs over `bicraft-rdata`, BIcraft's reader of R's
saved workspaces (`.RData`, `.rda`) and single-object files (`.rds`) in the XDR serialization
format, versions 2 and 3, plain or gzip-compressed. It gives a record of the file's data frames,
each a typed table. Nothing here has been compared with Desktop, and R itself was not run: the
fixtures were written by another implementation's writer (*Tests* below).

**Sources.** Microsoft Learn: the `RData.FromBinary` function page (signature
`RData.FromBinary(stream as binary) as any`; its one line says the result is a record of the data
frames of the file; no options, no example; updated 2026-03-20). The format was learnt by reading
two MIT-licensed readers, not ported: the Python package `rdata` (github.com/vnmabus/rdata, commit
0edddf4b692cf5c011976bd7b369ccea08aa5db5), files `rdata/parser/_parser.py` (file magics, item
types, flag bits, string encoding marks, the item layouts, alternative representations),
`rdata/parser/_xdr.py` (big-endian values), `rdata/missing.py` (the NA values) and
`rdata/conversion/_conversion.py` (factors, compact row names, encodings); and the C library
`librdata` (github.com/WizardMac/librdata, commit 321fd180f2b01e843a56e260cb68bdf19abaa4e2), files
`src/rdata_internal.h` (type codes, flag layout, encoding marks), `src/rdata_read.c` (the header
and version 3 encoding, environments, external pointers, weak references, namespaces and packages
in the reference table, byte code, compact sequences, `Date` and `POSIXct` classes) and
`src/rdata_write.c` (the units of `Date` and `POSIXct`). No other source was read; R's own sources
and manuals (GPL) and `pyreadr` (AGPL) were not. Only interoperability constants (magics, type
codes, flag bits) are taken over.

## Files

| Start | What |
|---|---|
| `1F 8B` | gzip (R's default for `save` and `saveRDS`): decompressed (all members, at most `Caps::max_bytes`), then read as below |
| `BZh`, `FD 37 7A 58 5A 00`, `28 B5 2F FD` | bzip2, xz, zstd: refused by name (no decoder in BIcraft's dependencies) |
| `RDX2\n`, `RDX3\n` | a workspace in the XDR format, version 2 or 3; the stream after it starts `X\n` |
| `RDA2\n`, `RDA3\n`, `RDB2\n`, `RDB3\n` | a workspace in the ASCII or native binary format: refused by name |
| `X\n` | a single object (`.rds`) in the XDR format |
| `A\n`, `B\n` | a single object in the ASCII or native binary format: refused by name |

After `X\n`, big-endian 32-bit integers: the format version (2 or 3, else refused), the R version
that wrote it and the oldest R version that reads it; in version 3 then a length and that many
bytes naming the native encoding of unmarked strings (`UTF-8`, `latin1`, `CP1252`, …). A
workspace's magic digit must equal the format version. A workspace's object is a pairlist whose
cells are tagged with the objects' names; a single-object file holds one item.

## Items

Each item starts with a 32-bit flags word: bits 0–7 the type, bit 8 "is an object", bit 9 "has
attributes", bit 10 "has a tag", bits 12–27 general-purpose levels (for strings, the encoding
mark). For a reference, bits 8–31 are the 1-based index into the reference table.

| Type | Name | Layout |
|---|---|---|
| 254, 0 | NULL | nothing |
| 241, 242, 253, 250, 252, 251 | base, empty, global environment, base namespace, unbound value, missing argument | nothing |
| 255 | reference | the index in the flags (index 0 is malformed) |
| 1 | symbol | a string item; added to the reference table |
| 249, 248, 247 | namespace, package, persistent name | added to the reference table; a placeholder integer, a count, that many string items |
| 4 | environment | added to the reference table first; a locked flag, then enclosure, frame, hash table and attributes items |
| 2, 3, 5, 6, 17, 239, 240 | pairlist, closure, promise, call, `...`, pairlist and call with attributes | attributes (if flagged; always for 239, 240), tag (if flagged), value, then the tail: another cell or a final item |
| 7, 8 | special and built-in function | a length and that many bytes |
| 9 | string | a length (-1 for `NA`) and that many bytes; encoding marks 2 bytes, 4 Latin-1, 8 UTF-8, 64 ASCII; none: the native encoding |
| 10, 13 | logical, integer | a length and that many integers; `NA` is −2³¹ |
| 14 | double | a length and that many IEEE doubles |
| 15, 24 | complex, raw | a length and 16 or 1 bytes each |
| 16 | character vector | a length and that many string items |
| 19, 20 | list, expression | a length and that many items |
| 21 | byte code | a count of repeated items, then the code item, a count of constants, each a type then more byte code (21), a call or pairlist of byte code (6, 2, 240, 239, 244 a definition with its position and type, 243 a back reference with its position) or an ordinary item |
| 22 | external pointer | added to the reference table first; protected and tag items |
| 23 | weak reference | added to the reference table |
| 25 | S4 object | nothing but its attributes |
| 238 | alternative representation | class (a pairlist: class symbol, package symbol, type), state and attributes items |

Every other type is a malformed file. Items whose attributes are flagged are followed by an
attribute pairlist (the pairlist-like types read theirs before the tag). A length of −1 for a vector
marks a long vector (2³¹ elements or more): refused. The reader keeps the vectors, lists, symbols
and attributes a data frame is made of; functions, environments, byte code and calls are read
past and kept only as what they are (a reference to an environment is never followed).

Alternative representations expanded: `compact_intseq` and `compact_realseq` (state: a double
vector of length, first value and step), `wrap_*` (state: a list whose first element is the
vector), and `deferred_string` whose state's first value is an integer vector (written as
integers; `NA` stays missing). A deferred conversion of doubles, and any other class, gives a
column that is an error.

Doubles: R's `NA` is a NaN whose low 32 bits are 1954 (`rdata`'s `R_FLOAT_NA`,
`0x7FF00000000007A2`; BIcraft also takes the quieted NaN with that payload); any other NaN is a
number, NaN.

## Data frames

A data frame is a list (type 19) whose `class` attribute includes `data.frame`. Its `names`
attribute names the columns (an empty or missing name becomes `Column<n>`); its `row.names`
attribute gives the row count: in the compact form an integer vector `NA, −n` (or `NA, n`),
otherwise its length. Row names themselves are not kept. A column whose length differs from the
row count makes the data frame an error saying which.

| Column | Read as |
|---|---|
| logical | logical, `NA` null |
| integer | `Int32.Type`, `NA` null |
| double | `Double.Type`, `NA` null, another NaN kept |
| character | text, decoded from its mark (Latin-1, UTF-8, ASCII; bytes when valid UTF-8) or the native encoding (UTF-8, Latin-1, Windows-1252; undeclared in version 2: valid UTF-8). Text in another encoding (ASCII text excepted) makes the column an error naming it |
| integer with class `factor` or `ordered` | text: the level of each code (1-based), `NA` null; a code outside the levels makes the column an error |
| double or integer with class `Date` | date: days since 1970-01-01, a fraction of a day dropped; not finite: an error in its cell |
| double or integer with class `POSIXct` | datetimezone at +00:00: seconds since 1970-01-01T00:00:00 UTC, to the microsecond (the last digit such a double holds); the `tzone` attribute is not applied; not finite: an error in its cell |
| double with class `integer64` | an error column (64-bit integers stored in doubles' bits are not read) |
| other classes | the values of the underlying type, the class ignored |
| list, complex, raw, a matrix (a `dim` attribute), other items | an error column saying why |

## In Power Query

`RData.FromBinary(stream)` returns a record with one field per data frame of a workspace, named as
the object and in the file's order (a repeated name keeps its first); the objects that are not data
frames are left out, as Learn's one line describes only data frames. A data frame that does not
read is an error in its field. A single-object file's data frame is the field `Data` (BIcraft's
reading: Learn describes only workspaces). Column names repeated in R get `_1`, `_2`, … as M's
names must be unique. A column BIcraft does not read is typed `any` and each of its cells is a
`DataSource.Error` saying why. Unsupported files (other compressions or formats, long vectors)
are errors naming the reason; bytes that are not an R file are a `DataFormat.Error`. Caps: the
decompressed stream at most four times the evaluator's `max_bytes`, the rows of a data frame at
most its `max_rows`, items nested at most 256 levels.

## Tests

`crates/rdata/src/tests.rs` writes streams with a test-only XDR writer (the reader's inverse):
every column type with missing values, versions 2 and 3, gzip, a closure with its environment
and byte code (every kind of constant), references to symbols and environments, compact and
wrapped vectors, encodings, and hostile streams (nesting past the cap, lengths past the end,
unknown types, long vectors, row counts past the cap). `crates/rdata/tests/data` holds files
written by the MIT Python package `rdata` 1.1.0's writer from synthetic data frames
(`SOURCE.txt`), read back as written: a workspace in versions 3 (gzip) and 2 (plain), a `.rds`
file, and bzip2 and xz files refused by name. `crates/rdata/tests/fuzz_smoke.rs` and the
cargo-fuzz target `rdata_read` read random and mutated inputs. `crates/data/src/m/tests_rdata.rs`
runs `RData.FromBinary` through the evaluator.

## Left

- bzip2, xz and zstd compression (no decoder in the dependencies), the ASCII and native binary
  formats, long vectors, a reference index of 0.
- `POSIXct`'s `tzone` (the time is given at UTC), `POSIXlt` (a list) and `difftime` units,
  `integer64`, deferred strings of doubles, matrix and list columns, row names as a column.
- Nothing compared with Desktop or with files R itself wrote.
