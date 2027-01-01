# Arrow IPC files (`Arrow.Document`, `Arrow.FromBinary`, `Arrow.ToBinary`, `crates/data/src/arrow.rs`)

Status (G108, 2026-12-11): the flat columns of Arrow IPC files and streams are read, and a table
is written as a stream. Nothing here was compared with Desktop. The reader is tested on files
BIcraft's tests assemble message by message, on its own writer's streams, and since 2026-12-26 on
streams pyarrow 27.0.0 wrote (`crates/databricks/testdata/SOURCE.txt`); what BIcraft writes was not
read by another implementation. Since that day a record batch can be read in place, its values left in the
file's bytes (`read_batches`), as the Databricks connector does with its results
([databricks-results.md](databricks-results.md)).

**Sources.** The Apache Arrow columnar format specification (arrow.apache.org, *Arrow Columnar
Format*: *Physical Memory Layout*, *Serialization and Interprocess Communication (IPC)*, *IPC
Streaming Format*, *IPC File Format*, *Dictionary Messages*) and its FlatBuffers schemas
(`format/Schema.fbs`, `format/Message.fbs` in apache/arrow, Apache-2.0), read for the layout only;
the FlatBuffers binary format as its public documentation describes it (google/flatbuffers,
*Internals*). No Arrow or FlatBuffers crate: the tables are read and written in
`crates/data/src/arrow.rs`. The Power Query M reference documents none of the three functions;
`#shared` of Desktop 2.159.1231.0 lists them with one required and one optional parameter
(`library_only` of `crates/mlang/tests/oracle/m_signatures.json`); everything else is BIcraft's
reading.

## Reading

`Arrow.Document(binary, options)` and `Arrow.FromBinary(binary, options)` behave alike: a file
(`ARROW1`, two padding bytes, the stream, the footer, its length, `ARROW1`) is read as the stream
it holds, up to the footer; a stream is a sequence of messages, each a continuation marker
(`0xFFFFFFFF`, absent in streams written before Arrow 0.15), the metadata's length, a FlatBuffers
`Message` and its body, ended by a zero length or the end of the bytes. The schema comes first;
dictionary batches give the values of dictionary-encoded columns (a delta batch appends to its
dictionary); every record batch adds rows. The options record must be empty or null.

| Arrow type | M type | Values |
|---|---|---|
| Null | `any` | nulls |
| Bool | `logical` | bit-packed |
| Int 8, 16, 32, 64 signed | `Int8.Type`, `Int16.Type`, `Int32.Type`, `Int64.Type` | exact |
| UInt 8, 16, 32, 64 | `Byte.Type`, `Int32.Type`, `Int64.Type`, `number` | exact |
| FloatingPoint half, single, double | `Single.Type`, `Single.Type`, `Double.Type` | half precision widened |
| Decimal 32, 64, 128 bits | `Decimal.Type` | exact up to 28 decimal places and M's decimal range, else a double; a negative scale multiplies |
| Date (days or milliseconds) | `date` | days since 1970-01-01 |
| Time 32 or 64 bits, any unit | `time` | 100 ns, rounded down |
| Timestamp, any unit | `datetime`, or `datetimezone` at offset 0 when the field has a time zone (Arrow stores UTC then) | 100 ns, rounded down |
| Duration, any unit | `duration` | 100 ns, rounded down |
| Utf8, LargeUtf8 | `text` | must be UTF-8 |
| Binary, LargeBinary, FixedSizeBinary | `binary` | |

A date or time out of M's range is a `DataFormat.Error` in its cell, as for Parquet.

**Refused** (unsupported, with the column's name): lists, structs, maps, unions, intervals,
run-end encoded and view columns (only flat columns are read), decimals of 256 bits, compressed
record batches (LZ4, ZSTD), big-endian files, tensors. A malformed file (an offset, a buffer or
a vtable outside its message, a cut message, a bad UTF-8 text, a dictionary index out of range)
is a catchable `DataFormat.Error`. Bounds: the evaluator's row and column limits, and four times
its byte limit for the text and binary values in all.

## Writing

`Arrow.ToBinary(table, options)` writes an IPC stream: the schema (every field nullable,
metadata version 5), one record batch, the end marker; every buffer padded to 8 bytes,
uncompressed. Column types come from the table's column types, or, for a column without one,
from the kind of its non-null values (several kinds are refused; only nulls gives a Null
column):

| M | Arrow |
|---|---|
| number of a whole-number type (`Int64.Type` … `Byte.Type`) | Int 64 signed (a fraction is an error) |
| other number | FloatingPoint double (decimals become doubles) |
| text, logical, binary | Utf8, Bool, Binary |
| date | Date, days |
| datetime | Timestamp, no time zone, in milliseconds (*) |
| datetimezone | Timestamp, time zone `UTC` (the instant), in milliseconds (*) |
| time | Time, 32 bits, in milliseconds (*; 64 bits in a shorter unit) |
| duration | Duration, in milliseconds (*) |

(*) or in the shorter unit that keeps every value of the column: microseconds, then nanoseconds when the years
(1677 to 2262) allow it.

Lists, records, tables, functions and types in cells are refused; the result is held to the
evaluator's byte limit.
