# Fuzzing (M7.3)

Input files are hostile. The project rule is **never crash**: every reader must return an `Err` or a value for
every input, with no panic, no hang and no unbounded allocation. Two layers check this:

| Layer | Where | Toolchain | When |
|---|---|---|---|
| Smoke tests | `crates/<crate>/tests/fuzz_smoke.rs` | stable, Windows + Linux | every `cargo test` / `cargo xtask ci`; ten times the inputs nightly (`cargo xtask heavy`, docs/history/ci.md) |
| cargo-fuzz targets | `fuzz/` (libFuzzer, coverage-guided) | nightly, Linux | on demand (campaigns) |

Both layers run the **same logic on the same input encodings**, so a reproducer found by one replays in the
other.

## Targets

| Target | Crate | What it calls | Input encoding |
|---|---|---|---|
| `opc_package` | opc | `Package::read_bytes`, `decode_text` on every part, `to_bytes` | ZIP bytes |
| `opc_text` | opc | `decode_text`, then `encode_text` → `decode_text` must give the same text | raw bytes |
| `pbix_package` | pbix | `Package::read_bytes`, `inventory`, `read_model`, `read_report` | ZIP bytes |
| `pbix_parts` | pbix | the same on a package built from the parts (skips the ZIP CRC check, so mutations reach the parts) | documents |
| `pbiviz_read` | pbix | `pbiviz::read_pbiviz` (a custom visual package, `visual.import_custom`); a package that reads keeps only `package.json` and `resources/…` | ZIP bytes |
| `import_readers` | engine | `readers::read_bytes` (`file.open` of `.vpax`, `.pbids`, M text, `.pqt`, CDM `model.json`, a Dataflow's `queryMetadata.json` with its `mashup.pq`, a CDM manifest with its schema documents, M11.36); what reads round-trips through TMSL | three frames: the reader, the file, the M or schema document |
| `macro_files` | engine | `macro.check` then `macro.run` of a damaged macro file on a small report (`testsupport/macro_files.rs`): a check changes nothing, a refused run neither, one Undo takes a run back whole | the file |
| `redact_files` | engine | `file.redact` on a damaged `model.bim`, template (`Settings`, `DataMashup` or page) or TMDL project, as a dry run then written (`testsupport/redact_files.rs`): no planted secret in an answer, the dry run's places are the run's | two frames: which piece, its bytes |
| `kept_files` | engine | `fuzz::kept_files`: the files of this user's cache folder, as they are and with the checksum they should have: report-derived aggregations, the columns of a kept table, the record of a file checked before, what a report last showed (put back in a report, `testsupport/kept_report.rs`), what is known of columns, what the tables of a PBIX were read from (both since 2027-01-01). What reads is written and read again. The sources a kept table names are left out: their paths would be read | which file (first byte modulo 6), then its bytes |
| `xpress9_decompress` | xpress9 | `decompress` (output capped at 4 MiB) | u32 LE expected length, then the stream |
| `xpress9_datamodel` | xpress9 | `inspect_datamodel`, `datamodel::detect_layout`, `decompress_datamodel` (cap 16 MiB) | `DataModel` part |
| `xpress9_blocks` | xpress9 | the same readers once the CRC-32 of every block header is made right (`testsupport/xpress9_blocks.rs`), so that sizes, flags and numbers that lie reach them, on the blocks this version writes: checksums, literals of eight bits each. On one thread, on three, by ranges, with blocks decoded ahead and with places of chunks that lie: the bytes the decoder ported from upstream gives, or an error | `DataModel` part |
| `xpress8_decompress` | xpress8 | `decompress_chunked` (cap 1 MiB) and `decompress_block` (first byte × 64 bytes) | chunked file |
| `parquet_read` | parquet | `read`, the footer's metadata and `nested::read` with small caps (100,000 rows, 64 columns, 1 MiB metadata, 4 MiB pages, 64 KiB values) | Parquet file |
| `access_read` | access | `Database::open`, `objects` and `read` of every table with small caps (10,000 rows, 64 KiB long values, 1 MiB of texts a table) | Access database (`.accdb`, `.mdb`) |
| `rdata_read` | rdata | `read` with small caps (4 MiB decompressed, 10,000 rows a frame, 64 levels of nesting) | R workspace (`.RData`) or `.rds` file, gzip or not |
| `xls_read` | data | `m::workbooks`: an Excel 5 to 2003 workbook opened (compound file, code page, shared strings, names), the tables and the first 100,000 cells of each sheet | `.xls` file, or its bare records |
| `zip_read` | data | `m::navigate::archive`: a ZIP archive's list of files (Zip64 too), and each file unpacked, 1 MiB in all | ZIP bytes |
| `xlsb_read`, `ods_read` | data | the same of an Excel binary workbook and of an OpenDocument sheet, repeated cells held to 1 MiB | documents: the package's parts |
| `powerpivot_workbook` | powerpivot | `read_workbook` and `read_backup` with small caps (4 MiB files, 1 MiB XML, 65,536 cells) | `.xlsx` package or `item.data` backup |
| `abf_parse` | abf | `Abf::parse`, every accessor, `to_writer().finish()`, which must parse again with the same file count | ABF bytes |
| `sqlite_database` | sqlite | `Database::from_bytes`, `column_names` and every row of every table (and `sqlite_master`) | SQLite image |
| `duckdb_database` | duckdb | `Database::open`, every view's table and every readable column of every table, on the input as it is and with its header and block checksums made right | DuckDB database |
| `duckdb_wal` | duckdb | `Database::open` of the database with its checksums made right, then `replay_wal_with_checkpoint` of the two logs as they are and with their entry checksums made right, and every readable column of every table | frames `[.wal, .wal.checkpoint, database]` |
| `vertipaq_idfmeta` | vertipaq | `parse_idfmeta`, `to_bytes` | `.idfmeta` |
| `vertipaq_idf` | vertipaq | `parse_idfmeta`, `split_idf`, `decode_data_ids` (max 2^16 rows) | frames `[idfmeta, idf]` |
| `vertipaq_dictionary` | vertipaq | `parse_dictionary` | `.dictionary` |
| `vertipaq_hidx` | vertipaq | `parse_hash_index` | `.hidx` |
| `vertipaq_column` | vertipaq | `decode_column_with_limits` (max 2^16 rows) under 8 encodings × 8 logical types | frames `[selector, idfmeta, dictionary, idf]` |
| `waiting_columns` | vertipaq | `GrowingColumn`: chunks of rows kept to be numbered later, given in every way an import gives them, then read as they are, by chunks and numbered: the column that pushing each row makes (`testsupport/waiting_columns.rs`) | 14 bytes a chunk: kind, rows, first number, step, range, blanks |
| `metadata_sqlitedb` | metadata | `read_sqlitedb` | SQLite image |
| `metadata_rows` | metadata | `build_model` then `apply_model_at` on the fixture rows edited by a byte script (6-byte ops: set int/text/real/blob/null, remove or duplicate a row) | script |
| `tmsl_read` | tmsl | `read`; a model that reads must `write` and read back | JSON (lossy UTF-8) |
| `tmdl_read` | tmdl | `parse` per file, `read_documents`; a model that reads must `write_documents` and read back | documents |
| `tmdl_merge` | tmdl | `merge` (the three-way merge by object, `file.merge`); a merge of three readable versions must parse, with ours' side of its conflicts and with theirs' | frames `[base, ours, theirs]` (lossy UTF-8) |
| `json_merge` | diff | `merge::merge_json` (`file.merge` of `model.bim` and PBIR files); a merge of three valid JSON versions must be JSON, and so must what one part of every marked conflict leaves | frames `[base, ours, theirs]` (lossy UTF-8) |
| `pbir_read` | pbir | `validate_documents`, `read_documents`, `check_names`; a report that reads must write and read back | documents |
| `layout_read` | layout | `read_layout`, `read_layout_with_summary` | JSON (lossy UTF-8) |
| `dax_expression` | dax | `parse_expression`, `validate` (no model), `validate_as` against a model, kind chosen by input length | text (lossy UTF-8) |
| `dax_query` | dax | `parse_query`, `validate_query` with and without a model | text (lossy UTF-8) |
| `mcp_handle` | mcp | `handle` on a fresh `Server`, one JSON-RPC message per line (≤ 64); every reply must be JSON | lines |
| `http_request` | mcp | `bicraft_http::parse_head` with the server's head limits and unique headers, then on a parsed head: the route (`/w/<id>/…`, viewer, files), the files path decoding and normalization, the login cookie, `Accept`, the MCP header checks, `authenticate` (API token, trusted header from a trusted and an untrusted peer, HS256 JWT) and the ACL | a request head (bytes) |
| `lsp_session` | lsp | `serve` over the bytes as a stream: `read_message` (headers, `Content-Length`, bodies), then each body through the server: lifecycle, document sync (whole and ranged changes), diagnostics, completion, hover, signature help, definition and formatting of DAX, M and TMDL documents (`untitled:` URIs in the seeds) | a framed message stream |
| `zip_extract` | engine | `bicraft_opc::for_each_zip_entry` under small caps (1000 entries, 4 MiB per entry, 8 MiB in all), every entry read to its end; every name must be plain and relative and the workspace sandbox must keep it inside the root | ZIP bytes |
| `tds_tokens` | sqlserver | `Tokens::next_token` until the end or an error (rows decoded against their `COLMETADATA`) | a TDS token stream |
| `pg_messages` | postgres | `proto::read_message` and `Backend::parse` over the stream, each `DataRow` value decoded by `types::decode` in text and binary form against the last row description, SASL continue messages through a SCRAM exchange | a PostgreSQL backend message stream |
| `mysql_packets` | mysql | `proto::read_packet` over the stream (sequence ids from the first packet), the first packet read by `parse_handshake`, each by `parse_err`, `parse_prepared`, `status`, `parse_column`, and `parse_row` and `parse_binary_row` against the columns read so far, each value decoded by `types::decode` (text) or `types::decode_binary` (binary) as its column's kind and as every other kind | a MySQL server packet stream |
| `db2_replies` | db2 | `ddm::read_dss` over the stream and `ddm::objects` of each structure; `SQLCARD` through `types::sqlca`, `SQLDARD` through `types::sqldard` and `QRYDSC` through `types::qrydsc` (three representations: big-endian, little-endian, hexadecimal floats), `QRYDTA` through `types::row` against the columns described so far, every value decoded by its kind | a DRDA reply stream |
| `hana_replies` | hana | `proto::read` over the stream (1 MiB cap per message) and each part through its parser: `types::metadata`, `types::row` against the columns described so far (every value decoder), `proto::parse_errors`, `proto::parse_fields`, `auth::server_data` and `auth::reply_proof` (the server's proof) under both SCRAM methods, `proto::parse_options`, `cesu::decode` and `types::decimal` on other parts | an SAP HANA reply stream |
| `exasol_replies` | exasol | `ws::read_message` over the stream (1 MiB cap per message; fragments, pings, pongs and close frames), each text through `proto::reply` and `json::parse`; `proto::public_key` then `rsa::PublicKey::from_hex` and an encryption; `proto::result_set` and `proto::fetched` against the columns described so far, every value through `types::value`; `types::DataType::parse` on each member | an Exasol WebSocket stream |
| `odata_payloads` | webdata | `csdl::parse` (`$metadata`), the URL checks, `odata::date` / `time` / `base64`, `odata::page_rows` against a column of every type (JSON light, verbose JSON, Atom), `legacy::from_atom`, the HTML reader (`bicraft_data::html`: parse, every table, a selector from the input), `hdfs::statuses` (a WebHDFS listing) and `hdfs::options` (a folder URL), `google_sheets::answer_error` (a Drive error answer), `google_sheets::spreadsheet_id` (a spreadsheet URL), and `google_analytics::parse_accounts`, `parse_metadata`, `parse_report` and `answer_error` (Google Analytics Admin and Data API answers), and `smartsheet::parse_page_list`, `parse_key_list`, `parse_table`, `answer_error` and `parse_iso` (Smartsheet API answers and dates) | text or bytes |
| `local_sql` | data | `m::local_sql::fuzz::exercise`: the statement parsed as a `SELECT` and as a `CREATE VIEW` in the SQLite and DuckDB dialects, and each statement that parses run over the engine's built-in tables and views (one that names itself, one outside the subset), at most 10,000 rows and 2 s | SQL text (lossy UTF-8) |
| `m_evaluate` | data | `m::load_m` (parsing and evaluation together, no file access, no connector) on the text as a query and as the one cell of a `#table`, which forces a value the query would leave unread; the default `Limits` but a 5 s wall-clock cap (the smoke test: 2 million units of work, 1 s); the error `load_m` makes of a panic on its evaluation thread is a finding | M text (lossy UTF-8) |
| `odbc_connection_string` | data | `m::odbc_drivers::parse` (ODBC attributes: braces, `}}`, the attribute and length caps), then `reach` (the driver map, the keyword checks) and `target_of` | an ODBC connection string (lossy UTF-8) |
| `snowflake_answers` | snowflake | `read_answer`: each body through `decode_body` (gzip by its magic, 1 MiB cap), the statement's answer through `parse_result`, partitions through `parse_partition`, the row caps (10 000 rows), every cell through the type readers | three frames: the HTTP 200 answer, partitions 1 and 2 |
| `databricks_answers` | databricks | `read_answer`: the `SUCCEEDED` answer's manifest (`truncated`, columns), the chunk loop the connector runs (inline `data_array`, `external_links` read as files, JSON or, for an `ARROW_STREAM` manifest, Arrow streams, `next_chunk_index`), the row caps (10 000 rows), every cell through the type readers | four frames, taken in the order the connector asks for them: the answer, then each chunk or link file |
| `clickhouse_answers` | clickhouse | `read_answer`: the names and types lines, each row against the types (every value reader), an exception text in place of a row, the line, column and row caps (10 000 rows) | an HTTP answer body |
| `bigquery_answers` | bigquery | `read_answer`: the `jobs.query` answer, then each `jobs.getQueryResults` poll and page in order (`jobComplete`, the job reference, the page token checks), the schema (nested records, depth and field caps), every cell against its field (every value reader, `TIMESTAMP` seconds, base64, records and repeated fields as JSON text), error objects, the row cap (10 000 rows) | three frames: the first answer, then two polls or pages |
| `salesforce_answers` | salesforce | `read_answer`: an object's `describe` (field names and types), then two `query` pages in order (`records`, `done`, the `nextRecordsUrl` checks), every value against its field (dates, times, date-times with their offset, currency objects, records as JSON text), the error array, the row cap (10 000 rows); `read_report`: the first frame as a report run (tabular reports only, columns by label, the `T!T` detail rows) | three frames: the describe, then two query pages |
| `trino_pages` | trino | `read_answer`: a stream of Trino statement pages (JSON objects one after another), each read as the client reads it: `nextUri`, the columns (their type names mapped to M types), every cell through the type readers, the `error` object; the column cap (10 000) and the row cap (10 000 rows) | concatenated JSON pages |
| `azstorage_answers` | azstorage | `read_containers`, `read_blobs`, `read_paths`, `read_tables`, `read_entities`, `read_error`: the Blob service's XML listings (no DTD, a node cap; `Encoded` names, `NextMarker`, properties), the Data Lake service's JSON path listing (members as text or JSON values), the Table service's JSON listings (tables, entities typed by their `odata.type` annotations), the XML and JSON error bodies (`odata.error` included), the item caps (10 000 items) | an HTTP answer body |
| `kusto_answers` | kusto | `read_answer` and `read_v1`: the v2 frames (the data set header, the primary result table, the progressive header, fragments and completion, the data set completion and its errors), an error object among the rows, each cell against its column's type, the frame, column and row caps (10 000 rows); the v1 `Tables` answer | a REST answer body |
| `xmla_answers` | xmla | `read_answer`: an XML for Analysis SOAP answer (no DTD, a node cap): the rowset's inline schema (its `row` type, `sql:field` names, `_xHHHH_` escapes, the `xsd` types), every cell against its column's type or its own `xsi:type`, a SOAP fault, an `Exception` anywhere with its `Messages`; the column cap (10 000) and the row cap |
| `cosmosdb_answers` | cosmosdb | `read_ids`, `read_page`, `answer::value`, `read_error`: a page of databases or collections (`Databases`, `DocumentCollections`, every item a text `id`), a page of documents each converted to an M value (records, lists, numbers past 64 bits, the 64-level nesting cap), the error body, the item caps (10 000 items) | an HTTP answer body |
| `resourcegraph_answers` | resourcegraph | `read_page`, `answer::cell`, `read_error`: a page of a Resource Graph answer in the table format (`columns` with `name` and `type`, `rows` the width of the columns) or the object-array format (columns in first-seen order), its `$skipToken`, `totalRecords` and `resultTruncated`, every cell converted to its column's M type (integers that fit 64 bits, ISO 8601 date-times, objects as records and lists at most 64 deep), and an error body's code, message and details; and Azure Cost Management's `cost::read_page` (a `value` list with its `nextLink`, or one object) and `cost::row` (each item's `properties` as every table's typed row) |
| `ldap_messages` | ldap | `ber::element_len`, `message::read_response`, `entry_row`, `message::read_request`: an LDAP v3 message (BER with definite lengths, single-byte tags, integers of at most 8 bytes) read as an answer (bind, search entry with its attributes and values, reference, search done with the paged results control, extended answer) and each entry converted to a row, or as a request (bind, unbind, search with its filter at most 16 deep, extended request); the message, attribute and value caps | an LDAP message |
| `amazons3_answers` | amazons3 | `read_buckets`, `read_objects`, `read_error`: S3's XML answers (no DTD, a node cap): a ListBuckets page (`Name`, `CreationDate`, `BucketRegion`, `ContinuationToken`), a ListObjectsV2 page (`Contents` with `Key`, `LastModified`, `Size`, `StorageClass`; `CommonPrefixes`; `IsTruncated` with or without `NextContinuationToken`), the item cap, an `Error` body (`Code`, `Message`, `Region`, `Endpoint`) |
| `athena_answers` | athena | `read_catalogs`, `read_databases`, `read_tables`, `read_status`, `read_started`, `read_results`, `types::value`, `read_error`: Athena's JSON answers (serde_json's nesting limit, an item cap of 1 000): a page of ListDataCatalogs, ListDatabases or ListTableMetadata (columns and partition keys, `NextToken`), a GetQueryExecution status (`State`, `StateChangeReason`, `AthenaError`), a GetQueryResults page (`ColumnInfo`, rows of optional `VarCharValue`s, each read as every mapped column type), a JSON 1.1 error body (`__type`, `message`) | an HTTP answer body |
| `deltasharing_answers` | deltasharing | `read_answer`, `read_list`, `read_error`, `read_profile`, `read_schema`: the newline-delimited JSON of a table query (a `protocol` line, a `metaData` line with its Delta schema and partition columns, `file` lines with pre-signed URLs and partition values; Delta-format, change-data-feed and asynchronous lines refused), a listing page (`items`, `nextPageToken`), an error body (`errorCode`, `message`), a profile file, a Delta schema |
| `ocsp_answer` | http | `check_answer`: the OCSP answer a responder sent about a client certificate, checked as the server checks it (response status, basic response, responder id, nonce, the delegated responder's certificate, every single response with its CertID, status and dates, the signature with aws-lc-rs) against the client certificate and its issuer's certificate, both parsed from the input too | three frames: the DER answer, the client certificate, the issuer's certificate |
| `report_image` | render | `image_size`, `image_rgba` at 32 × 32: PNG, JPEG, GIF, WebP and SVG report images | image bytes |
| `font_faces` | render | `face_server::parse` and `decode`, then a `FaceServer` over a folder holding the input as `fuzz.ttf`: indexed, read, cut to the glyphs asked | font file, or a server's answer |
| `arrow_read` | data | `arrow::read` with small caps (10,000 rows, 64 columns, 1 MiB of texts); what reads is written again | Arrow IPC file or stream |
| `data_snapshot` | data | `store::read_snapshot` (`.pbi/bicraft-data.bin`) on the input, and on a file made around the input as its body, so mutations get past the DEFLATE | snapshot, or its body |
| `local_files` | data | `m::load_m_with` of the queries Get data writes over a local CSV, JSON, Excel, Parquet, XML or text file, through the direct loaders and the evaluator; a workbook is zipped from its parts | two frames: the query, the file (documents for a workbook) |
| `pdf_read` | data | `pdf::pages` and `pdf::tables` with small caps | PDF file |
| `oledb_connection_string` | data | `m::oledb_providers::parse`, `reach` and `source_of` | an OLE DB connection string (lossy UTF-8) |
| `bpa_rules` | bpa | `parse_rules` and `analyze` over a small model | three frames: a rule file or one expression, its scope, a measure's DAX |
| `script_exchange` | scripts | `exchange::read_records`, `read_table`, `write_table` (what a Python or R process answers) | exchange text |
| `format_strings` | locale | `vb::format`, `format_ungrouped`, `format_date`, `format_number`, `datefmt::format`, `parse::value` | a number (8 bytes), a culture (1 byte), the format or the text |
| `visual_sources` | tsbuild | `bundle` and `bundle_with` minified and mapped, the documents as modules and as plain scripts; `minify_css` twice gives the same (`visual.build`) | documents, the first the entry |
| `auth_tokens` | auth | embed tokens (the input as a token, and as a payload signed again), JWTs, key sets, access lists, token files, proxy ranges, redirect queries | text |
| `mashup_read` | pbix | `DataMashup::read`, `MashupMetadata::read`; what reads writes back the same bytes | `DataMashup` part |
| `package_ranges` | pbix | `Package::open_deferring_if` on a file with every part left on disk, `large::read_data_model_streamed`, `storage::read_part` | ZIP bytes |
| `model_files` | engine | a sample PBIX with one file of its backup replaced: `file.open`, `table.rows`, `dax.evaluate`, `model.storage_stats`, `model.validate` | two frames: the file's place, its bytes |
| `dax_answers` | engine | `dax.evaluate` of a small model with blanks, odd numbers and an item within itself (`testsupport/asked_model.rs`), limit 1 s | the text of a query |
| `session_texts` | engine | the command that reads each text a person brings: `visual.paste`, `shape_map.set_map`, `theme.import`, `translations.import`, `project.test`, `tmdl.apply`, `dax.apply_define`, `file.open` of a `model.bim`, `report.apply` | two frames: the command, the text |
| `fhir_answers`, `opensearch_answers`, `oracle_answers`, `hive_replies` | fhir, opensearch, oracle, hive | the logic of these crates' smoke tests (`hive_replies`: up to four replies, the rows read against the input's own schema) | an answer |
| `rdl_outline` | rdl | `outline` | `.rdl` file |
| `viewer_answers` | web, ui | what the browser app, the desktop's remote mode and the control channel read: snapshots, answers of actions, commands, files and sessions, relayed control requests, a new embed token; the event stream, whose events must not depend on how the network cuts it | the size of the stream's chunks (1 byte), then the text |
| `kube_objects` | controller | `Config::from_json`, then two reconciliations over an in-memory API server; the second must change nothing | three frames: a configuration, a `BicraftWorkspace` (or a list), a Deployment |

Encodings (implemented in `fuzz/src/lib.rs` and in each smoke test's `smoke` module):

- **frames(n)**: the first `n − 1` frames are `[u32 LE length][bytes]` (length clamped to what is left); the
  last frame is the rest.
- **documents**: repeated `[u16 LE name length][name][u32 LE data length][data]` (clamped, at most 4096).
  Names are paths (`tables/Sales.tmdl`, `definition/report.json`, `Report/Layout`, …).

Model contexts: the `dax_*` fuzz targets bind against `crates/dax/tests/oracle/model.bim` (read with
`bicraft-tmsl`); the dax smoke test cannot depend on tmsl (layering) and builds a similar model by hand.

**MCP safety**: `mcp_handle` drops, before they reach the server, every message in which any decoded JSON key
or string contains (ASCII case-insensitive) `open`, `inspect`, `save`, `project`, `file`, `path` or `dir`. That
removes `open_file`, `inspect_file`, `save`, `save_as`, `new_project`, the `file.*` / `project.*` commands and
any path argument, so fuzzing never reads or writes files. The smoke test `fs_messages_are_filtered` checks
the filter.

## Smoke tests (stable Rust)

Each `fuzz_smoke.rs` runs every seed, then N mutated inputs, through the target's logic. The mutation engine
is `testsupport/smoke.rs`, which each includes by a `#[path]` attribute (43 of them held a copy until
2026-12-24): a xorshift64 PRNG seeded from the target name, and 1–6 mutations per input (bit flip, random
byte, truncation, insertion, range deletion, interesting integers at widths 1/2/4/8, splice and crossover with
another seed, chunk duplication, dictionary tokens, small increments). Deterministic: the same inputs on every
run and platform.

Each run fails when an input **panics** (the input is saved to `<temp>/bicraft-fuzz-smoke-<target>-crash.bin`),
takes longer than **3 s** in a debug build on a quiet machine (`-slow.bin`; an input over it is timed again
beside a fixed piece of work, which says how much slower the machine is just then: `testsupport/pace.rs`), or makes no progress for **60 s** (a watchdog saves
`-hang.bin` and aborts the process).

| Crate | Targets | Inputs per run | Debug time (Windows) |
|---|---|---|---|
| opc | opc_package, opc_text | 30 000 + 50 000 | 0.5 s |
| xpress9 | xpress9_decompress, xpress9_datamodel, xpress9_blocks | 10 000 + 8 000 + 1 500 | 4 s (xpress9_blocks not among them; 3.3 s for the three on Linux) |
| abf | abf_parse | 15 000 | 5.5 s |
| sqlite | sqlite_database, sqlite_wal (smoke only: mutated `-wal` files applied to a SQLite-written WAL-mode database, 2026-12-14) | 15 000 + 4 000 | 2.6 s + under 1 s |
| duckdb | duckdb_database | 15 000 | 10 to 25 s, by machine load (12 s with the 0.5 MB 128-bit BitPacking, 0.8 MB Chimp and Patas, 0.1 MB storage version 68, 0.2 MB Roaring and 0.3 MB ZSTD seeds, 2026-12-17; 28 s with the 0.4 MB nested-types seed the same day; 13 s with the 1 MB ALP and ALPRD seed alone, 2026-12-16) |
| duckdb | duckdb_wal over nine databases and their logs (rows, ALTER TABLE, refused ALTERs, STRUCT field updates, two checkpoints DuckDB was stopped in, one with a `.wal.checkpoint`), then duckdb_wal_log for `wal.duckdb`, `walschema.duckdb` and `walstruct.duckdb` and duckdb_wal_checkpoint_cpheader (smoke only: one log alone mutated next to its database, since most of a framed input is the database; it found a planted unchecked index in 2,000 inputs where the framed run did not, 2026-12-17) | 3 000 + 4 × 3 000 | 27 to 34 s with other builds loading the machine (2026-12-17; 11 s with six pairs and two log runs); 129 s at 30 000 inputs each with six pairs |
| vertipaq | 5 targets | 5 × 50 000 | 0.5 s |
| vertipaq | waiting_columns | 150 | 6 s (Linux) |
| metadata | metadata_sqlitedb, metadata_rows | 6 000 + 6 000 | 4.5 s |
| tmsl | tmsl_read | 20 000 | 3 s |
| tmdl | tmdl_read | 10 000 | 6–9 s |
| pbir | pbir_read | 600 | 5.5 s |
| layout | layout_read | 10 000 | 6–8 s |
| dax | dax_expression, dax_query | 40 000 + 30 000 | 1.7 s |
| mcp | mcp_handle (+ filter check), http_request | 2 000 + 20 000 | 4–9 s (http_request: not timed on Windows) |
| lsp | lsp_session | 2 000 | 12 s (debug build, other builds loading the machine, 2026-12-21) |
| pbix | pbix_package, pbix_parts, pbiviz_read, data_mashup (smoke only) | 3 000 + 3 000 + 3 000 + 3 000 | 3 s (pbiviz_read: 0.05 s; data_mashup: not timed) |
| engine | import_readers, zip_extract, macro_files (1 500), redact_files (smoke only: `file.redact` on a damaged model.bim, settings part and `DataMashup`) | 3 000 + 3 000 + 1 500 + 2 400 | 0.3 s (zip_extract, redact_files: not timed on Windows; redact_files 7 s on Linux) |
| sqlserver | tds_tokens, fabric_answers (smoke only: the Fabric REST API's listing pages, workspaces, items and error bodies, 2026-12-15), synapse_answers (smoke only: Azure Resource Manager's listing pages, subscriptions, Synapse workspaces, SQL pools and error bodies, 2026-12-17) | 20 000 + 20 000 + 20 000 | 0.1 s + not timed |
| postgres | pg_messages | 20 000 | 1.8 s |
| mysql | mysql_packets | 20 000 | 0.2 s |
| db2 | db2_replies | 20 000 | 0.2 s |
| hana | hana_replies | 20 000 | 0.05 s |
| exasol | exasol_replies | 20 000 | 0.1 s (estimated) |
| webdata | odata_payloads | 20 000 | 1 s (estimated) |
| data | m_evaluate, odbc_connection_string, local_sql, m_scans (smoke only) | 3 000 (each evaluated twice) + 3 000 + 3 000 + 3 000 | 2 s (odbc_connection_string, m_scans: not timed; local_sql 0.12 s, 2026-12-17) |
| snowflake | snowflake_answers | 50 000 | 0.3 s |
| databricks | databricks_answers | 50 000 | 0.3 s |
| clickhouse | clickhouse_answers | 50 000 | not timed |
| bigquery | bigquery_answers | 50 000 | not timed |
| salesforce | salesforce_answers | 50 000 | not timed |
| trino | trino_pages | 50 000 | not timed |
| kusto | kusto_answers | 50 000 | not timed |
| xmla | xmla_answers | 50 000 | not timed |
| azstorage | azstorage_answers | 50 000 | not timed |
| cosmosdb | cosmosdb_answers | 50 000 | not timed |
| resourcegraph | resourcegraph_answers | 50 000 | not timed |
| ldap | ldap_messages | 50 000 | not timed |
| amazons3 | amazons3_answers | 50 000 | not timed |
| athena | athena_answers | 50 000 | not timed |
| deltasharing | deltasharing_answers | 50 000 | not timed |
| fhir | fhir_answers (smoke only: search Bundles turned into rows, nested tables read, CapabilityStatements and OperationOutcome bodies, 2026-12-16) | 50 000 | not timed |
| http | ocsp_answer | 20 000 | 0.15 s |
| render | report_image, font_faces, org_pictures, long_images | 3 000 + 1 500 | 0.5 s (Linux, 4 cores) |
| data | arrow_read, data_snapshot, local_files, and long_documents (long inputs, once each) | 20 000 + 15 000 + 1 500 | 3 s (Linux; estimated from the longer runs) |
| data | xls_read, xlsb_read, ods_read | 3 × 20 000 | 1 s (Linux, 4 cores) |
| data | zip_read | 20 000 | not timed |
| bpa | bpa_rules, long_rules_and_expressions | 6 000 | not timed |
| dax | long_expressions (long inputs, once each) | — | not timed |
| scripts, locale, tsbuild, auth | script_exchange, format_strings, visual_sources, auth_tokens | 30 000, 40 000, 1 500, 30 000 | not timed |
| pbix | mashup_read, package_ranges | 20 000 + 1 500 | not timed |
| engine | dax_answers | 3 000 | 1.7 s |
| engine | model_files, session_texts | 600 + 1 500 | 21 s with import_readers and zip_extract (Linux, one test at a time) |
| engine (unit tests: private readers) | kept_files, column_parts (smoke only: columns of texts and of moments cut into parts, each part giving every row a value with the same piece as its own; the program cuts columns of 131,072 values and more, too many for a fuzzer) | 4 000 + 300 | 1 s + 3 s (Linux) |
| web | viewer_answers, long_event_streams (two long streams, once each) | 20 000 | 0.5 s (Linux) |
| controller | kube_objects | 10 000 | 1 s (Linux) |

Environment variables:

- `BICRAFT_FUZZ_SMOKE_ITERS=<n>`: mutated inputs per target (overrides the default), e.g. a long local run.
- `BICRAFT_FUZZ_REPLAY=<absolute path>`: run one saved input (a smoke reproducer or a cargo-fuzz artifact) through the
  target and nothing else (tests run in the crate directory, so use an absolute path); with a test filter, e.g.
  `BICRAFT_FUZZ_REPLAY=$PWD/crash.bin cargo test -p bicraft-tmdl --test fuzz_smoke tmdl_read`.
- `BICRAFT_FUZZ_SEED_DIR=<dir>`: write each target's seeds to `<dir>/<target>/seed-NNN`. This is how
  `fuzz/corpus/` is generated:
  ```bash
  BICRAFT_FUZZ_SEED_DIR="$PWD/fuzz/corpus" BICRAFT_FUZZ_SMOKE_ITERS=0 cargo test --test fuzz_smoke \
    -p bicraft-opc -p bicraft-xpress9 -p bicraft-abf -p bicraft-sqlite -p bicraft-duckdb -p bicraft-vertipaq \
    -p bicraft-metadata -p bicraft-tmsl -p bicraft-tmdl -p bicraft-pbir -p bicraft-layout \
    -p bicraft-dax -p bicraft-mcp -p bicraft-pbix -p bicraft-sqlserver -p bicraft-webdata     -p bicraft-data -p bicraft-snowflake -p bicraft-databricks -p bicraft-hana -p bicraft-clickhouse -p bicraft-kusto -p bicraft-xmla -p bicraft-azstorage -p bicraft-cosmosdb -p bicraft-resourcegraph -p bicraft-ldap -p bicraft-amazons3 -p bicraft-athena -p bicraft-deltasharing -p bicraft-exasol -p bicraft-bigquery -p bicraft-salesforce -p bicraft-trino
  ```

## Servers that never stop (database clients)

A database server is input too: a hostile or broken one can send rows without end, answer every
continuation with nothing, or send its answer one byte at a time, each byte within the socket's
read timeout. Every client ends each loop the server drives within a bound it chooses itself
(2026-12-13, branch `fix/db-client-bounds`):

- **A total deadline per statement.** The TCP clients (`hana`, `db2`, `postgres`, `mysql`,
  `sqlserver`, `hive` on SASL or bare TCP) read and write through `bicraft_data::wire::Timed`, under
  TLS: each read still waits at most the read timeout, and once the statement's command timeout
  has passed since it was sent, the next read or write fails ("the statement did not finish
  within N s (CommandTimeout)"), the connection then dropped. The sign-in runs under the connect
  timeout plus the command timeout. Snowflake and Databricks check their statement deadline
  (`max_wait`) before each result partition or chunk, not only while polling; each of their HTTP
  requests is also bounded by `request_timeout`, and Hive's HTTP transport by the command timeout.
- **Row caps.** Every row-returning read stops at the caller's `max_rows` (`ConnectErrorKind::Limit`);
  SAP HANA's `describe` (a `LIMIT 0` statement) now takes no row at all, so it reads one reply.
- **Progress.** A Db2 continuation (`CNTQRY`) answered by an empty query block and no end is a
  protocol error, where the client asked again forever; Hive's fetches end at the first empty row
  set, Databricks' chunks at 1,000,000, Snowflake's partitions at 100,000.

Each is tested against the crate's fake server: a drip proxy (`bicraft_data::wire::fake::drip_proxy`)
that hands the server's answer on one byte every 20 ms once the client has sent a padded statement
(`a_slow_drip_answer_stops_at_the_command_timeout` in `fake_hana`, `fake_db2`, `fake_pg`,
`fake_mysql`, `fake_tds`, `fake_hive`), HANA rows on a description, a Db2 query that never ends,
and slow Snowflake partitions and Databricks chunks; each seen to fail without its change.
The Exasol client (2026-12-13, `crates/exasol`) has the same deadline (a drip proxy in `fake_exasol`'s
`hostile_servers_stop_fast`), caps each WebSocket message at the reply limit (256 MiB by
default; frames without end and one oversized frame stop at it), answers at most 100,000 control
frames per message, and fetches no more rows than the result set announced.
The Trino client (2026-12-14, `crates/trino`) bounds a whole statement, `nextUri` chain included, by the
command timeout (each HTTP request by what is left of it), each page at 64 MiB and the answer at
`max_response_bytes` (1 GiB by default), and sends the cancel (`DELETE` on the last `nextUri`)
when it stops early; an endless chain of pages, a stalled server and a drip are tested in
`fake_trino`'s `hostile_answers_are_bounded_and_cancelled`.
Still bounded by the deadline alone, with no count: PostgreSQL, MySQL and SQL Server messages read
and discarded (notices, a second result set's rows, rows after an error), Db2 warning-only rows.

## Hostile questions (the plan by blocks)

The plan by blocks ([batch-evaluation.md](batch-evaluation.md)) answers every DAX question, those of a server's readers too. Its other random
comparisons draw questions that somebody could write; these draw the others (2026-12-29, [G1088](../gaps-open.md#g1088-hostile-questions-to-the-plan-by-blocks-what-is-left-2026-12-29)). Each is an answer or an error in words, within its
limit. A hook writes down every panic, whichever thread it is on and whoever caught it: `Session::execute` makes an error of one, and a loop of the pool only says that it gave nothing.

| Test (`crates/engine/src/`) | What it asks | In the gate |
|---|---|---|
| `preview_eval_batch_hostile_tests.rs`, `a_question_made_of_any_pieces_…` | questions of 30 families, their expressions replaced by those of others or by odd ones (tree by tree, so that most are still DAX), or their text broken, of models without rows, of one row, all blank, their keys twice, their numbers infinite, NaN or at the ends of their types, texts of odd characters, 10,000 members; with measures in a ring, items within themselves, relationships in rings; most with every loop cut anywhere (`bicraft_env::seams`), on 1, 2, 3 or 8 threads | 600 |
| the same, `a_function_given_anything_…` | each function of the catalogue, its arguments of any type and size, in four places | 400 |
| the same, `a_question_of_any_depth_or_width_…` | 36 shapes nested, or repeated: functions, variables, measures, columns, filters, rows, statements | 2, 40 and 400 (up to 30,000 with `BICRAFT_HOSTILE_CASES=100`) |
| the same, `an_item_within_itself_…`, `a_blank_among_values_…` | the faults found | all |
| `preview_eval_batch_lasting_tests.rs` | the same questions again and again under four limits of memory, some stopped anywhere: nothing stays reserved; four readers who leave at any moment while a model is edited and undone: each answer is that of its version; a file replaced or cut on the disk while questions read it | 312 a limit, 60 edits, 12 files |
| `crates/engine/tests/fuzz_smoke.rs`, `dax_answers` | the text of 14 questions mutated byte by byte (`testsupport/asked_model.rs`); the `dax_answers` cargo-fuzz target asks the same | 3,000 |

`BICRAFT_HOSTILE_CASES` and `BICRAFT_HOSTILE_SEED` ask more or others, `BICRAFT_HOSTILE_LIMIT` under a limit of memory, `BICRAFT_HOSTILE_SAID=1` counts the errors by their words. A question that ends the program
is in the file `BICRAFT_HOSTILE_TRACE` names. `what_a_question_takes_is_what_it_reserved` (ignored: a tool) prints what the process takes for each question over a large table beside what the question reserved.

Asked on 2026-12-29 (Linux, 4 cores, test build):

| Family | Seeds | Questions | Answered | Not valid | Errors in words | Out of time | No room | Faults |
|---|---|---|---|---|---|---|---|---|
| made of any pieces | 21 (before the corrections) | 60,000 | 24,351 | 24,967 | 10,501 | 181 | 0 | 0 |
| the same, under a limit of 300,000 bytes | 22 | ended in its third minute | | | | | | F22 |
| the same, corrected | 22 | 60,000 | 22,015 | 25,166 | 9,637 | 184 | 2,998 | 0 |
| the same, no limit | 31 | 40,020 | 16,052 | 16,791 | 7,057 | 120 | 0 | 0 |
| the same, under a limit of 1,000,000 bytes | 51 | 6,000 | 2,372 | 2,452 | 1,017 | 34 | 125 | 0 |
| functions given anything | 9000000 and on, 500001 and 500008 (1 and 8 threads) | 166,000 | 91,873 | 17,209 | 56,918 | 0 | 0 | 0 |
| depth and width, sizes 1 to 1,000 and 3,000 to 30,000 | none | 360 | | | | | | F24, F25; 3 past their limit at 10,000 and 30,000 (G1088) |
| texts mutated (`dax_answers`) | its own | 300,000 | not counted | | | | | 0 |

A panic planted in a loop of `RANKX` was found, and its question made smaller, in the first 600. Over 15,600 questions a session, some refused and some stopped, nothing stays reserved for one; what the session keeps is
the same from the 60th on under limits of 256 KB and 4 MB, and under 1 and 64 MB its results fill their share of the limit (an eighth) little by little, the oldest going first (90 KB at the start and 109 at the end under 1 MB).
Read beside: every sort of the plan by blocks and what compares its rows, its divisions, `clamp`, `split_at` and `select_nth_unstable`, the allocations sized from data, and those of `crates/scan`. Not read: `preview_eval_*` outside the plan but for its sorts.


## Seeds

Only our own committed material: the crates' fixtures (`crates/sqlite/tests/fixtures/*.db`,
`crates/duckdb/tests/fixtures/*.duckdb.gz` and `*.duckdb.wal.gz`, gunzipped,
`crates/metadata/tests/fixtures/synthetic_metadata.sqlitedb`, `crates/tmsl/tests/fixtures/sales.bim`,
`crates/tmdl/tests/fixtures/*`, `crates/pbir/tests/fixtures/sales.Report`,
`crates/layout-bb/tests/fixtures/shop_layout.json`, `crates/xpress9/tests/vectors/*.x9`, the DAX oracle corpus),
plus files built in the smoke tests (synthetic ABF backups, VertiPaq column files from the layouts in
`docs/formats/vertipaq.md`, `bicraft_pbix::synthetic::pbix`, ZIP packages, MCP sessions). **Never put files
from `$BICRAFT_TESTDATA` (client material) in `fuzz/corpus`.**

`fuzz/corpus/<target>/` holds the seeds (9 MB, measured 2026-12-23). The corpus libFuzzer grows during a campaign goes to a
separate directory outside the repo (see below), never into `fuzz/corpus`.
`kept_files` has its seeds written by `cargo test -p bicraft-engine --lib kept_files`, with the same variables.
Every target has some since that day (29 had none, and cargo-fuzz does not start without the folder), except
`access_read`, whose seeds are the crate's own files: give it `crates/access/tests/data` instead.

## cargo-fuzz campaigns (Linux)

One-time setup on a Linux machine:

```bash
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked
```

`fuzz/` is its own workspace (excluded from the root one), so `cargo xtask ci` never builds it with
libFuzzer; its `fuzz` step only checks on stable that every target compiles and that `fuzz/Cargo.lock`
matches (`cargo check --manifest-path fuzz/Cargo.toml --all-targets --locked`, docs/history/ci.md). After a
version bump, refresh the lock with `cargo update -w --manifest-path fuzz/Cargo.toml`. Build outside
the checkout (on a Linux-side target dir):

```bash
cd fuzz   # from the repository root
cargo +nightly fuzz build --target-dir ~/target/bicraft-fuzz        # every [[bin]] of fuzz/Cargo.toml
cargo +nightly fuzz list
```

The engine built so takes over 10 GB of memory in one compiler process (measured 2026-12-28: stopped by the system on a
machine of 16 GB). There, `-s none` with `CARGO_PROFILE_RELEASE_OPT_LEVEL=1`, and nothing else built meanwhile.

Run one target (the first corpus directory receives new inputs; the second is the read-only seed set):

```bash
mkdir -p ~/fuzzwork/corpus/tmdl_read ~/fuzzwork/artifacts/tmdl_read
cargo +nightly fuzz run --target-dir ~/target/bicraft-fuzz tmdl_read \
  ~/fuzzwork/corpus/tmdl_read fuzz/corpus/tmdl_read -- \
  -max_total_time=300 -rss_limit_mb=1536 -timeout=10 \
  -artifact_prefix=$HOME/fuzzwork/artifacts/tmdl_read/ -print_final_stats=1
```

- `-timeout=10`: an input slower than 10 s is a finding (`timeout-*`).
- `-rss_limit_mb=1536`: peak RSS above 1.5 GB (or one allocation above it) is a finding (`oom-*`). The
  binaries run under AddressSanitizer; a quiet target sits around 400–600 MB.
- Run several targets in parallel (one process each, `xargs -P`); 11 at a time fit in 20 cores / 16 GB.

A crash, timeout or OOM writes `crash-*`, `timeout-*` or `oom-*` into the artifact prefix. Minimize it with
`cargo +nightly fuzz tmin <target> <file>`, list the finding below, and add a regression test holding the
minimized input in the crate with the fix (or, for a binary input, a seed in `fuzz/corpus/<target>/`).

## Campaign results

2026-10-13, WSL Ubuntu, 20 cores, nightly + cargo-fuzz 0.13.2 (libFuzzer, ASan), every target 300 s,
11 targets in parallel. "cov" is libFuzzer's edge coverage, "ft" its feature count.

| Target | Executions | exec/s | cov | ft | Peak RSS | Crashes / timeouts / OOMs |
|---|---:|---:|---:|---:|---:|---|
| opc_package | 1 701 013 | 5 651 | 2 503 | 9 735 | 592 MB | 0 / 0 / 0 |
| opc_text | 29 111 401 | 96 715 | 104 | 238 | 582 MB | 0 / 0 / 0 |
| pbix_package | 239 978 | 797 | 8 649 | 17 648 | 504 MB | 0 / 0 / 0 |
| pbix_parts | 132 525 | 440 | 9 077 | 24 333 | 517 MB | 0 / 0 / 0 |
| xpress9_decompress | 448 679 | 1 490 | 520 | 1 665 | 391 MB | 0 / 0 / 0 |
| xpress9_datamodel | 861 219 | 2 861 | 684 | 2 344 | 479 MB | 0 / 0 / 0 |
| abf_parse | 430 058 | 1 428 | 1 843 | 6 038 | 449 MB | 0 / 0 / 0 |
| sqlite_database | 492 811 | 1 637 | 2 237 | 8 512 | 498 MB | 0 / 0 / 0 |
| vertipaq_idfmeta | 24 970 405 | 82 958 | 387 | 714 | 468 MB | 0 / 0 / 0 |
| vertipaq_idf | 15 587 870 | 51 786 | 503 | 1 035 | 467 MB | 0 / 0 / 0 |
| vertipaq_dictionary | 5 881 481 | 19 539 | 1 092 | 3 179 | 391 MB | 0 / 0 / 0 |
| vertipaq_hidx | 15 325 043 | 50 913 | 366 | 755 | 487 MB | 0 / 0 / 0 |
| vertipaq_column | 7 732 296 | 25 688 | 1 433 | 3 876 | 419 MB | 0 / 0 / 0 |
| metadata_sqlitedb | 149 121 | 495 | 3 547 | 10 527 | 495 MB | 0 / 0 / 0 |
| metadata_rows | 72 615 | 241 | 2 545 | 7 942 | 479 MB | 0 / 0 / 0 |
| tmsl_read | 518 626 | 1 723 | 2 278 | 8 792 | 469 MB | 0 / 0 / 0 |
| tmdl_read | 109 074 | 362 | 5 717 | 25 945 | 488 MB | 0 / 0 / 0 (round-trip check then skipped for inputs with ```; F1, since fixed) |
| pbir_read | 6 552 | 21 | 3 931 | 14 411 | 496 MB | 0 / 0 / 0 |
| layout_read | 117 420 | 390 | 2 901 | 8 459 | 472 MB | 0 / 0 / 0 |
| dax_expression | 712 997 | 2 368 | 3 829 | 13 124 | 500 MB | 0 / 0 / 0 |
| dax_query | 676 601 | 2 247 | 5 573 | 15 407 | 492 MB | 0 / 0 / 0 |
| mcp_handle | 20 406 | 67 | 7 008 | 22 922 | 526 MB | 0 / 0 / 0 |

No panic, timeout (> 10 s) or OOM (> 1.5 GB) in about 105 million executions. No slow unit was reported.
`pbir_read` (~48 ms per input under ASan, mostly `validate_documents`) and `mcp_handle` are the slowest targets
and deserve longer campaigns.

2026-12-11, Linux, 4 cores, nightly + cargo-fuzz 0.13.2 (libFuzzer, ASan), the two server targets
1 200 s each, side by side under `nice -n 19`, from the seeds of `fuzz/corpus`:

| Target | Executions | exec/s | cov | ft | Peak RSS | Crashes / timeouts / OOMs |
|---|---:|---:|---:|---:|---:|---|
| http_request | 17 766 879 | 14 793 | 1 509 | 5 076 | 525 MB | 0 / 0 / 0 |
| zip_extract | 918 031 | 764 | 2 694 | 10 426 | 524 MB | 0 / 0 / 0 |

2026-12-23, Linux, 4 cores, nightly + cargo-fuzz 0.13.2 (libFuzzer, ASan), the targets added that day, 150 s each, three side
by side, `-rss_limit_mb=2560 -timeout=10`, from the seeds of `fuzz/corpus`. A short run; the longer one is below.

| Target | Executions | cov | Peak RSS | Crashes / timeouts / OOMs |
|---|---:|---:|---:|---|
| data_snapshot | 594 054 | 1 445 | 400 MB | 0 / 0 / 0 |
| arrow_read | 7 735 313 | 1 292 | 562 MB | 0 / 0 / 0 |
| font_faces | 208 873 | 3 811 | 293 MB | 0 / 0 / 0 |
| local_files | 29 123 | 13 328 | 484 MB | 0 / 0 / 0 |
| pdf_read | 573 458 | 4 302 | 511 MB | 0 / 0 / 0 |
| odbc_connection_string | 1 911 585 | 1 407 | 542 MB | 0 / 0 / 0 |
| oledb_connection_string | 1 139 794 | 1 471 | 521 MB | 0 / 0 / 0 |
| bpa_rules | 23 233 | 5 489 | 453 MB | 0 / 0 / 0 |
| script_exchange | 1 440 651 | 889 | 526 MB | 0 / 0 / 0 |
| visual_sources | 16 288 | 21 112 | 424 MB | 0 / 0 / 0; stopped early by a panic of swc that `bundle` answers with an error (the target no longer stops on those) |
| format_strings | 190 768 | 2 703 | 637 MB | 0 / 0 / 0 |
| auth_tokens | 904 981 | 2 774 | 492 MB | 0 / 0 / 0 |
| mashup_read | 14 341 907 | 184 | 445 MB | 0 / 0 / 0 |
| package_ranges | 30 614 | 6 740 | 328 MB | 0 / 0 / 0 |
| model_files | 472 | 21 066 | 654 MB | 0 / 0 / 0 |
| session_texts | 3 849 | 34 321 | 761 MB | 0 / 0 / 0 |
| fhir_answers | 614 694 | 2 690 | 512 MB | 0 / 0 / 0 |
| opensearch_answers | 733 792 | 1 992 | 510 MB | 0 / 0 / 0 |
| oracle_answers | 1 544 792 | 1 430 | 519 MB | 0 / 0 / 0 |
| hive_replies | 565 500 | 528 | 95 MB | 0 / 0 / 0 |
| rdl_outline | 2 971 975 | 1 981 | 476 MB | 0 / 0 / 0 |
| lsp_session | 9 351 | 4 640 | 665 MB | 0 / 0 / 0 |

The same day, the stable smoke tests with more inputs under a 6 GB limit of address space, each input within 3 s:
report_image 12 000 000 (after F9; 211 s), arrow_read 8 000 000, format_strings 5 000 000, auth_tokens, script_exchange and
mashup_read 3 000 000 each, data_snapshot 1 500 000, bpa_rules 600 000, pdf_read 150 000, visual_sources 100 000, font_faces
80 000, package_ranges 60 000, local_files 40 000, session_texts 30 000, model_files 12 000: no finding but F9.

2026-12-23 and 24, Linux, 4 cores, nightly 1.103 + cargo-fuzz 0.13.2 (libFuzzer, ASan), **every target**, two at a time under
`nice`, `-rss_limit_mb=2560 -timeout=10`, from the seeds of `fuzz/corpus`: 600 s each, 1 200 s for most of the slow ones.
Builds and tests ran beside them for part of the time. The table holds each target's last run, 1.6 billion executions in
all, without a crash, timeout or out-of-memory. Before it, `package_ranges` (twice), `opc_package` and `access_read` stopped on
a defect, since fixed (F18, F27), and two targets on something else:

- `m_evaluate`: an endless list ran to the target's own limit of 5 s, twice, and reached libFuzzer's 10 s; the limit is 1 s now.
- `xpress9_datamodel`: LeakSanitizer reported 32 bytes the standard library holds for a thread that was ending. 9 000 runs of
  that input showed no leak; the target ran again with `-detect_leaks=0`.

| Target | Time | Executions | cov | ft | Peak RSS |
|---|---:|---:|---:|---:|---:|
| abf_parse | 600 s | 2 087 344 | 1 972 | 6 994 | 472 MB |
| access_read | 1200 s | 257 416 | 2 846 | 12 237 | 863 MB |
| amazons3_answers | 600 s | 8 738 521 | 2 406 | 9 118 | 503 MB |
| arrow_read | 600 s | 54 692 058 | 1 374 | 3 463 | 522 MB |
| athena_answers | 600 s | 4 686 462 | 2 504 | 8 616 | 686 MB |
| auth_tokens | 600 s | 7 958 112 | 3 009 | 11 902 | 586 MB |
| azstorage_answers | 600 s | 10 229 396 | 5 254 | 21 442 | 597 MB |
| bigquery_answers | 600 s | 17 798 827 | 2 974 | 10 980 | 624 MB |
| bpa_rules | 1200 s | 375 457 | 7 082 | 15 706 | 465 MB |
| clickhouse_answers | 600 s | 17 698 059 | 2 170 | 9 781 | 578 MB |
| cosmosdb_answers | 600 s | 13 625 798 | 2 101 | 6 034 | 747 MB |
| data_snapshot | 600 s | 3 534 404 | 1 493 | 5 288 | 407 MB |
| databricks_answers | 600 s | 13 164 456 | 3 078 | 10 801 | 590 MB |
| dax_expression | 600 s | 2 152 298 | 7 411 | 28 104 | 697 MB |
| dax_query | 600 s | 1 497 450 | 10 030 | 32 146 | 582 MB |
| db2_replies | 600 s | 6 768 691 | 1 839 | 8 475 | 132 MB |
| deltasharing_answers | 600 s | 11 975 427 | 2 894 | 12 739 | 631 MB |
| duckdb_database | 600 s | 97 140 | 4 550 | 17 972 | 859 MB |
| duckdb_wal | 600 s | 87 885 | 4 687 | 18 804 | 795 MB |
| exasol_replies | 600 s | 4 318 954 | 2 025 | 7 020 | 527 MB |
| fhir_answers | 600 s | 3 830 817 | 2 999 | 11 626 | 665 MB |
| font_faces | 600 s | 1 476 294 | 6 013 | 22 598 | 739 MB |
| format_strings | 600 s | 1 960 530 | 2 823 | 13 489 | 677 MB |
| hana_replies | 600 s | 12 861 084 | 1 248 | 5 701 | 516 MB |
| hive_replies | 600 s | 8 647 040 | 1 264 | 4 934 | 123 MB |
| http_request | 600 s | 17 908 447 | 1 549 | 5 079 | 548 MB |
| import_readers | 600 s | 4 746 736 | 9 823 | 36 648 | 751 MB |
| json_merge | 600 s | 613 324 | 2 677 | 12 612 | 521 MB |
| kube_objects | 600 s | 4 436 890 | 5 332 | 14 291 | 546 MB |
| kusto_answers | 600 s | 7 749 256 | 4 206 | 18 476 | 594 MB |
| layout_read | 600 s | 673 238 | 3 654 | 11 146 | 515 MB |
| ldap_messages | 600 s | 71 680 524 | 839 | 1 824 | 638 MB |
| local_files | 1200 s | 564 582 | 15 638 | 50 544 | 615 MB |
| local_sql | 600 s | 2 650 377 | 10 011 | 38 253 | 619 MB |
| lsp_session | 1200 s | 161 933 | 5 291 | 13 276 | 682 MB |
| m_evaluate | 1200 s | 1 069 157 | 10 945 | 34 031 | 1196 MB |
| mashup_read | 600 s | 157 084 528 | 184 | 225 | 537 MB |
| mcp_handle | 1200 s | 169 890 | 15 327 | 47 536 | 835 MB |
| metadata_rows | 1200 s | 582 737 | 3 777 | 18 201 | 562 MB |
| metadata_sqlitedb | 600 s | 835 222 | 4 533 | 14 279 | 541 MB |
| model_files | 1200 s | 8 743 | 21 835 | 27 047 | 690 MB |
| mysql_packets | 600 s | 6 519 629 | 1 217 | 5 080 | 559 MB |
| ocsp_answer | 600 s | 95 547 304 | 805 | 1 318 | 469 MB |
| odata_payloads | 600 s | 583 650 | 8 244 | 26 257 | 528 MB |
| odbc_connection_string | 600 s | 10 328 891 | 1 458 | 3 610 | 574 MB |
| oledb_connection_string | 600 s | 5 201 956 | 1 522 | 5 061 | 575 MB |
| opc_package | 600 s | 9 896 113 | 2 947 | 11 106 | 618 MB |
| opc_text | 600 s | 234 032 167 | 108 | 245 | 586 MB |
| opensearch_answers | 600 s | 4 286 646 | 2 148 | 8 039 | 656 MB |
| oracle_answers | 600 s | 9 144 279 | 1 625 | 6 761 | 543 MB |
| package_ranges | 1200 s | 577 381 | 8 655 | 23 448 | 720 MB |
| parquet_read | 600 s | 4 623 835 | 4 916 | 20 114 | 513 MB |
| pbir_read | 1200 s | 437 635 | 5 592 | 20 953 | 634 MB |
| pbiviz_read | 600 s | 5 510 366 | 3 550 | 11 798 | 587 MB |
| pbix_package | 600 s | 1 421 730 | 10 182 | 22 227 | 576 MB |
| pbix_parts | 600 s | 778 115 | 12 096 | 36 817 | 626 MB |
| pdf_read | 600 s | 3 409 525 | 4 889 | 22 057 | 558 MB |
| pg_messages | 600 s | 5 047 472 | 2 126 | 8 616 | 559 MB |
| powerpivot_workbook | 600 s | 800 640 | 7 464 | 24 376 | 552 MB |
| rdata_read | 600 s | 14 002 532 | 2 048 | 9 401 | 938 MB |
| rdl_outline | 600 s | 15 516 882 | 3 243 | 14 067 | 481 MB |
| report_image | 1200 s | 3 462 706 | 18 099 | 67 243 | 464 MB |
| resourcegraph_answers | 600 s | 6 436 141 | 3 411 | 11 876 | 645 MB |
| salesforce_answers | 600 s | 10 362 913 | 2 876 | 10 019 | 603 MB |
| script_exchange | 600 s | 8 472 810 | 897 | 3 464 | 556 MB |
| session_texts | 1200 s | 55 977 | 38 055 | 71 482 | 820 MB |
| snowflake_answers | 600 s | 12 781 575 | 3 477 | 12 132 | 576 MB |
| sqlite_database | 600 s | 2 983 652 | 2 691 | 13 218 | 582 MB |
| tds_tokens | 600 s | 18 372 382 | 1 372 | 5 710 | 642 MB |
| tmdl_merge | 600 s | 992 988 | 2 329 | 12 992 | 479 MB |
| tmdl_read | 600 s | 422 516 | 7 278 | 33 757 | 533 MB |
| tmsl_read | 600 s | 3 382 269 | 2 606 | 11 119 | 548 MB |
| trino_pages | 600 s | 15 413 143 | 3 262 | 11 836 | 610 MB |
| vertipaq_column | 600 s | 53 341 036 | 1 538 | 4 515 | 483 MB |
| vertipaq_dictionary | 600 s | 34 137 617 | 1 147 | 3 988 | 449 MB |
| vertipaq_hidx | 600 s | 178 426 002 | 309 | 704 | 523 MB |
| vertipaq_idf | 600 s | 79 752 132 | 538 | 1 156 | 559 MB |
| vertipaq_idfmeta | 600 s | 156 453 814 | 396 | 745 | 463 MB |
| viewer_answers | 600 s | 2 168 773 | 4 189 | 14 955 | 673 MB |
| visual_sources | 1200 s | 2 997 526 | 32 160 | 103 546 | 1200 MB |
| xmla_answers | 600 s | 8 736 078 | 3 811 | 11 732 | 482 MB |
| xpress8_decompress | 600 s | 47 556 968 | 148 | 535 | 402 MB |
| xpress9_datamodel | 600 s | 371 011 | 1 451 | 4 653 | 452 MB |
| xpress9_decompress | 600 s | 1 895 498 | 989 | 3 138 | 432 MB |
| zip_extract | 600 s | 1 116 911 | 2 828 | 10 956 | 564 MB |

2026-12-28, Linux, 4 cores, nightly + cargo-fuzz 0.13.2, one hour a target from the seeds of `fuzz/corpus`, other builds beside. The three first
under ASan, from a small package outside the repository that holds these crates alone; `kept_files` without it, at `opt-level=1`, in two processes.

| Target | Executions | cov | Peak RSS | Crashes / timeouts / OOMs |
|---|---:|---:|---:|---|
| xpress9_blocks | 469 783 | 2 894 | 478 MB | 0 / 0 / 0 |
| waiting_columns | 15 508 (4 a second: up to 40,000 rows a chunk) | 7 954 | 694 MB | 0 / 0 / 0 |
| databricks_answers | 17 841 778 | 3 961 | 583 MB | 0 / 0 / 0; its corpus had no Arrow file before |
| kept_files | 17 085 529 | 5 669 | 197 MB | 0 / 0 / 0; none took a second |

The same day, on stable Rust: kept_files 6 000 000 inputs, column_parts 80 000, 20 000 files of aggregations damaged under a right CRC-32 and asked
three questions each (5 304 were read), 100 000 drawn columns that wait to be numbered, 12 000 drawn questions over parts of columns: no finding.

2027-01-01, Linux, 4 cores, nightly 1.103 + cargo-fuzz 0.13.2, other builds beside. `waiting_columns` under ASan, from the corpus of its first hour; `dax_answers` without it, at `opt-level=1` and without the trace of comparisons, in two processes of two hours each, from a
small package outside the repository. Compiled so, the engine takes some 14 GB: 12 GB of swap beside the 16 GB of the machine were enough.

| Target | Executions | cov | Peak RSS | Crashes / timeouts / OOMs |
|---|---:|---:|---:|---|
| waiting_columns | 108 561 in 4 hours | 8 796 | 829 MB | 0 / 0 / 0; one input was said to take 24 s while the machine had no memory left, and takes 0.1 s |
| dax_answers | 19 683 099 | 50 042 | 433 MB | 0 / 0 / 0 |

## Findings

| Id | Target | Kind | Reproducer | Location | Status |
|---|---|---|---|---|---|
| F1 | tmdl_read | round trip (not a crash) | `expression_with_a_fence_line_round_trips` (`crates/tmdl/tests/round_trip.rs`) | `crates/tmdl/src/write.rs`, `Writer::expression` / `needs_fence` | fixed (M7.3) |
| F2 | (probe) vertipaq | memory amplification within the cap | see below | `crates/vertipaq/src/lib.rs`, `DEFAULT_MAX_ROWS` | fixed (M7.3) |
| F3 | (probe) xpress9 / pbix | memory amplification within the cap | see below | `crates/pbix/src/lib.rs`, `MAX_DATA_MODEL_BYTES` | fixed (M7.3) |
| F4 | (code reading) opc | no aggregate cap | — | `crates/opc/src/package.rs`, `Package::read` | fixed (M7.3) |
| F5 | tmdl_read (smoke, 100 000 inputs) | round trip (not a crash) | smoke input #42697 (`BICRAFT_FUZZ_SMOKE_ITERS=100000`) | `crates/tmdl/src/write.rs`, `Emitter::prop` / `classify` | fixed (2026-11-04) |
| F6 | snowflake_answers (smoke, seeds) | wrong refusal (not a crash) | the seed partition with `-62135596800.000000000` (0001-01-01) | `crates/snowflake/src/types.rs`, `millis` | fixed (2026-12-02) |
| F7 | (code reading) http | control bytes accepted in a header value | `control_bytes_in_a_header_value_are_refused` (`crates/http/src/tests.rs`) | `crates/http/src/lib.rs`, `parse_head` | fixed (2026-12-11) |
| F8 | (black-box probe) opc | memory amplification before the entry cap | the `zip64_declaring` seed of `zip_extract`; `a_declared_count_past_the_cap_is_refused_before_the_archive_is_opened`, `a_huge_directory_is_refused_before_it_is_read_whole` (`crates/opc/src/extract.rs`) | `crates/opc/src/extract.rs`, `for_each_entry` | fixed (2026-12-11) |
| F9 | report_image (600,000 inputs, long inputs) | work and memory past any bound | `svgs_that_ask_for_too_much_are_not_drawn` (`crates/render/src/imgs.rs`) | `crates/render/src/imgs.rs`, `arcs_fit`, `references_fit`, `drawable` | fixed (2026-12-23) |
| F10 | (probe) tsbuild | recursion past the bracket count | `nesting_without_brackets_is_refused` (`crates/tsbuild/src/tests.rs`) | `crates/tsbuild/src/nesting.rs` | fixed (2026-12-23) |
| F11 | (probe) engine | recursion in the YAML parser of test files | `yaml_limits_depth_nodes_and_size` (`crates/engine/src/citest_tests.rs`) | `crates/engine/src/citest_yaml.rs`, `parse` | fixed (2026-12-23) |
| F12 | bpa_rules (long inputs) | a text multiplied by each call; quadratic time | `long_rules_and_expressions` (`crates/bpa/tests/fuzz_smoke.rs`) | `crates/bpa/src/eval.rs`, `made_text`; `tokens.rs` | fixed (2026-12-23) |
| F13 | (probe) data | quadratic time: fields of a JSON object or a record, `Xml.Tables` columns; cubic: repeated headers | `long_documents` (`crates/data/tests/fuzz_smoke.rs`) | `crates/data/src/m/json.rs`, `eval.rs`, `lib/table.rs`, `lib/xmldoc.rs` | fixed (2026-12-23) |
| F14 | (probe) dax | quadratic time: `SWITCH`, variables, new columns, diagnostics | `long_expressions` (`crates/dax/tests/fuzz_smoke.rs`) | `crates/dax/src/typecheck.rs`, `binder.rs`, `lib.rs` | fixed (2026-12-23) |
| F15 | (probe) every XML reader | quadratic time in the XML parser: attributes, namespaces | `xml_of_too_many_attributes_or_namespaces_does_not_fit` (`crates/opc/src/text.rs`) | `crates/opc/src/text.rs`, `xml_fits` | fixed (2026-12-23) |
| F16 | (long inputs) web | quadratic time: the event stream of an embedded report searched again from its start at each chunk | `long_event_streams` (`apps/bicraft-web/tests/fuzz_smoke.rs`) | `apps/bicraft-web/src/protocol.rs`, `EventReader::push` | fixed (2026-12-23) |
| F17 | (measured) bpa | quadratic time: rules that compare each object with every other, stopped by their step budget and so incomplete past 1,000 measures or so | `the_default_rules_finish_on_a_model_of_thousands_of_objects` (`crates/bpa/tests/fuzz_smoke.rs`) | `crates/bpa/src/pairs.rs`, `names.rs` | fixed (2026-12-23) |
| F18 | package_ranges | allocation: a part left in the file, or a large stored one, was given the size its header declares, 4 GB for a few bytes | `a_part_is_given_the_room_its_compressed_bytes_can_fill`, `a_part_past_the_end_of_the_archive_is_refused` (`crates/opc/src/package.rs`) | `crates/opc/src/package.rs`, `read_parts`; `deferred.rs`, `most_bytes` | fixed (2026-12-23) |
| F19 | (code reading) engine | allocation: the number of aggregations a kept file says it has made room for as many, 300 bytes for each byte of the file, before its CRC-32 was looked at: the program stopped | `a_count_that_lies_makes_no_room` (`crates/engine/src/preview_eval_aggs_disk.rs`) | `crates/engine/src/preview_eval_aggs_disk.rs`, `read_file` | fixed (2026-12-28) |
| F20 | (code reading) engine | allocation: classes that no value has, in a kept aggregation whose CRC-32 is right; each question makes room for every one | `classes_no_value_has_are_refused` (same file) | the same | fixed (2026-12-28) |
| F21 | (code reading) databricks | work past any bound: a decimal of four bytes written with up to 10,000 places | `decimals_of_too_many_places_are_not_read` (`crates/databricks/tests/fuzz_smoke.rs`) | `crates/databricks/src/arrow.rs`, `holds` | fixed (2026-12-28) |
| F22 | hostile questions (seed 22 under a limit of memory; without one too) | the program ended: the stack overflowed, which no `catch_unwind` holds | `an_item_within_itself_ends_in_words` (`crates/engine/src/preview_eval_batch_hostile_tests.rs`), `frames_one_in_another_do_not_fill_the_stack` (`preview_eval_batch_run.rs`) | `crates/engine/src/preview_eval_batch_run.rs`, `Run::map`, `Drop for Frame` | fixed (2026-12-29) |
| F23 | (code reading) engine | an order that is none: a blank equal to a zero, to an empty text and to FALSE, sorted among values of several types; a sort may panic | `a_blank_among_values_of_several_types_leaves_one_order` (same file) | `crates/engine/src/preview_eval_batch_cols.rs`, `ranked` | fixed (2026-12-29) |
| F24 | hostile questions (depth) | the time limit passed: 8 to 12 s for 2, the translation of a question looked at no clock | `a_question_of_any_depth_or_width_is_answered_or_told_why_not` (same file) | `crates/engine/src/preview_eval_batch_plan.rs`, `within_bounds` | fixed (2026-12-29) |
| F25 | hostile questions (width) dax | quadratic time: definitions of a query that name one another | `long_queries` (`crates/dax/tests/fuzz_smoke.rs`) | `crates/dax/src/query.rs`, `Aug::Indexed` | fixed (2026-12-29) |
| F26 | (a test that failed) engine | a question served first was refused for a column while the others' memory was on its way back | `a_question_refused_among_others_is_answered_in_its_turn` (`crates/engine/src/memory_limit_tests.rs`) | `crates/engine/src/preview.rs`, `grow_in_turn` | fixed (2026-12-29) |
| F27 | access_read | panic: `ORDER BY` of a saved query over more than 20 rows whose texts hold punctuation or accents (whose order is refused), or NaN: each was equal to every other, which is no order | `the_order_of_a_sort_is_total` (`crates/access/src/sql.rs`) | `crates/access/src/sql.rs`, `order`; `query.rs` | fixed (2026-12-31) |

**F1: TMDL writer emits a fence the reader cannot close.** The reader accepts an indented multi-line
expression containing a line that is just ```` ``` ````. When the writer fences that expression (because it
also has leading/trailing whitespace or an empty last line), the inner ```` ``` ```` line closes the fence
early and the output fails to read: `tables/T.tmdl:9: expected an object type or property name, found
```````. Minimal model: table `T`, column `C`, property `e` = `"a\n```\nb"`. Fix idea: never fence an expression
that contains a ```` ``` ```` line (or choose a representation the reader round-trips). The smoke test and the
fuzz target skip the round-trip check for inputs containing ```` ``` ```` (`has_fence`); remove that skip with
the fix. The reproducer is the text of the regression test.

*Fixed in M7.3 (fuzz findings).* TMDL has no escape inside a fence, so the writer never fences a body
with a line that is ```` ``` ```` apart from whitespace (`closes_fence`); it writes the indented form,
which our reader reads with leading and inner whitespace intact. Only whitespace and empty lines at
the very end of such a body are lost (the indented form trims them). The `has_fence` skips are gone
from `crates/tmdl/tests/fuzz_smoke.rs` and `fuzz/src/lib.rs`; regression test
`expression_with_a_fence_line_round_trips` (`crates/tmdl/tests/round_trip.rs`).

**F2: VertiPaq row cap allows ~4 000 000× amplification.** A 144-byte `.idf` plus a 264-byte `.idfmeta` (one
RLE run of 2^26 rows) makes `decode_column` with default `Limits` return 67 108 864 cells: 24 B each (1.6 GB)
plus 256 MB of data ids, in 0.65 s (release). Bounded, but enough to exhaust a small machine from a tiny
file. The fuzz targets use `max_rows = 2^16` for that reason. Suggestion: callers derive `Limits::max_rows`
from the partition/table row count in `metadata.sqlitedb`, or check runs against `SegmentStats::row_count`
and the segment's `records`, and/or lower the default.

*Fixed in M7.3 (fuzz findings).* RLE legitimately describes any number of rows in 8 bytes (a constant
column), so the input size cannot bound the output; the limits do, before allocation. `Limits` gains
`max_bytes` (default `DEFAULT_MAX_BYTES` = 1 GiB: 4 B per data id, plus one `CellValue` per cell and the
bytes of every text cell copied from the dictionary), and `DEFAULT_MAX_ROWS` drops from 2^26 to 2^24
(16 Desktop segments). `decode_data_ids` no longer reserves the declared row count up front; a hybrid
segment's RLE entries must cover its `records` before anything is reserved for them. The engine preview
keeps passing its own `max_rows`. Regression tests `rle_bomb_is_refused_by_default_limits`,
`byte_budget_bounds_ids_cells_and_text`, `claimed_rows_need_rle_entries`
(`crates/vertipaq/tests/synthetic.rs`).

**F3: `DataModel` decompression allows ~43 000× amplification.** `compress_datamodel` turns 256 MiB of
zeros into a 6 249-byte part; `pbix::read_model` decompresses with `MAX_DATA_MODEL_BYTES` = 4 GiB, so a
~100 KB `DataModel` part can make it allocate 4 GiB. Suggestion: cap relative to the part size (Power BI's
real ratio is far below 1 000×) or make the limit configurable from the engine.

*Fixed in M7.3 (fuzz findings).* `pbix::DataModelLimits` (used by `read_model` / `write_model` and their
`_with` variants) accepts `min(max_bytes, max(part size × max_ratio, min_allowance))`: by default
4 GiB, 1 000× and 64 MiB (Desktop's parts expand about 7×). The sizes declared by the chunk envelopes are <!-- perf-guard: ok (a size ratio) -->
checked first, so a lying part fails with `Error::DataModelTooLarge` before any decoding;
`xpress9::decompress_datamodel` also sums the declared sizes against its `limit` up front. Regression
tests `data_model_expansion_is_capped_relative_to_the_part` (`crates/pbix/tests/write_model.rs`) and
`declared_sizes_are_checked_before_decoding` (`crates/xpress9/tests/datamodel_writer.rs`).

**F4: no total cap across ZIP parts.** `MAX_PART_BYTES` (4 GiB) applies per part; a package with many
deflate-bomb parts (deflate reaches ~1 000×, overlapping entries more) can exceed memory in total.
Suggestion: a total decompressed-bytes budget in `Package::read`.

*Fixed in M7.3 (fuzz findings).* `opc::ReadLimits { max_part_bytes, max_total_bytes }` (defaults
`MAX_PART_BYTES` = 4 GiB, `MAX_PACKAGE_BYTES` = 8 GiB) with `Package::read_with` / `read_bytes_with` /
`open_with`; `read`/`read_bytes`/`open` use the defaults. Each part is checked against its declared size
and then read through a bound of `min(part cap, budget left)`, so understated sizes cannot get past
either cap. Errors: `PartTooLarge { part, limit }`, `PackageTooLarge { limit }`. Regression tests
`total_decompressed_size_is_capped` and `lying_sizes_are_caught_while_reading`
(`crates/opc/src/package.rs`).

**F5: TMDL writer emits JSON keys as property lines.** Found by a 100 000-input smoke run
(`BICRAFT_FUZZ_SMOKE_ITERS=100000 cargo test -p bicraft-tmdl --test fuzz_smoke`, input #42697; the
gate's default 10 000 does not reach it). An extended property's JSON value (`= {...}`) can carry
any key; under an unknown block of the model it went through the nested property writer, which
wrote each key as a bare TMDL line (`a b: 1`, or U+FFFD followed by ` = [true,null]`). The reader takes a
property name as a run of letters, digits and `_`, so the output did not read back: `model.tmdl:31:
expected an object type or property name`. Minimal model: `model Model` / `block` /
`extendedProperty Ext =` with the JSON `{"a b": 1}`.

*Fixed 2026-11-04.* A nested object, or a collection of objects, with a key that is not a TMDL
keyword (or whose singular keyword would be empty, as for a key `s`) is written as one
`key: <compact JSON>` line and reads back as that text, which writes the same line again. A
`translations` block is checked the same way, through its nested collections. An object's own
unknown key that is no keyword (only TMSL can bring one) is dropped rather than written
unreadable. The reader now takes `ref = x` and `ref: x` as a property named `ref` instead of a
broken reference. Regression test `json_keys_that_are_not_keywords_read_back`
(`crates/tmdl/tests/round_trip.rs`).

**F6: Snowflake timestamps outside 1677–2262 were refused.** Writing the `snowflake_answers`
seeds, a partition holding the first instant M can hold, `-62135596800.000000000` (0001-01-01, in
the SQL API's seconds-since-the-epoch form), failed to read: `unexpected DateTime value`. The
reader counted the instant in nanoseconds, and an i64 of nanoseconds covers only 1677-09-21 to
2262-04-11, so every `TIMESTAMP_NTZ`, `TIMESTAMP_LTZ` or `TIMESTAMP_TZ` value outside those years
failed the query, though M dates reach 0001 to 9999.

*Fixed 2026-12-02.* `millis` counts in milliseconds, with a flag for a fraction left below the
millisecond (still rounded toward the earlier instant). Regression test
`timestamps_cover_the_m_date_range` (`crates/snowflake/src/types.rs`), seen red first. The
Databricks reader parses `YYYY-MM-DD` text into days and milliseconds and never had the limit.

**F7: control bytes in a header value.** Writing the `http_request` target: `parse_head` trimmed
a header value but accepted a bare CR, NUL or another control byte inside it, and the value went
on to handlers, logs and the controller's gateway. *Fixed 2026-12-11*: a value with a C0 control
byte other than tab is a 400 (RFC 9110 §5.5). Regression test seen red first.

**F8: ZIP memory before the entry cap.** On the black-box run of `bicraft-cli serve` (stage 3
security review, [web-deployment.md](web-deployment.md)), a 92 MB upload holding a million empty
entries took the server from 17 MB to 231 MB before the entry cap refused it: the zip crate reads
the whole central directory into memory, and reserves room for the count a zip64 end record
declares, before an entry can be counted. *Fixed 2026-12-11*: `for_each_entry` checks every
declared zip64 count before it opens the archive and reads the directory under a budget (512 bytes
per allowed entry, plus 1 MiB); the same upload now peaks at 18 MB. Both regression tests seen red
first; the declared-count archive is a `zip_extract` seed.

## Where things live

| Path | What |
|---|---|
| `fuzz/Cargo.toml` | the cargo-fuzz crate (`[workspace] members = ["."]`, excluded from the root workspace) |
| `fuzz/src/lib.rs` | what each target does, input encodings, MCP filter, metadata script |
| `fuzz/fuzz_targets/<target>.rs` | one-line libFuzzer entry points |
| `fuzz/corpus/<target>/` | seeds (regenerate with `BICRAFT_FUZZ_SEED_DIR`) |
| `crates/*/tests/fuzz_smoke.rs` | the stable smoke tests |
