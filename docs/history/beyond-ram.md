# Beyond RAM

Goal: BIcraft opens and queries models whose data does not fit in memory, never returns a value
different from Desktop's, and never crashes. Today the 100 M-row bench model peaks at 5.4 GB
(6.9 GB with report-derived aggregations) on a 31 GB machine whose free memory varies between
2.6 and 15 GB. This note lists where the memory goes,
what can be dropped, the options, the staged plan, and what lots 1 to 5, the groupings by ranges, the
re-read work and the values read on demand do (`docs/history/storage-engine.md` describes the engine itself).

## Where memory goes today

Per session, for data read from a VertiPaq backup (PBIX `DataModel`, PBIP `cache.abf`):

| # | What | Size | Lifetime |
|---|---|---|---|
| 1 | The package: every PBIX part in memory, the compressed `DataModel` included (parts over 4 GiB stay in the file, read by range; under a budget the `DataModel` stays in the file, lot 2) | the file (10 M: 91 MB) | the open file (saves write it back) |
| 2 | The backup (`VertipaqStore`). Since 2026-12-23, without a budget: the compressed `DataModel` again and, while a query reads its columns, at most the last 32 MiB decompressed, and those of the column being read ([storage-engine.md](storage-engine.md#only-the-blocks-a-query-reads-2026-12-23)). Before, and still for a part under 2 MiB or a PBIP's `cache.abf`: the decompressed backup, held whole | compressed, 10 M: 91 MB; whole, 10 M: 109 MB, 100 M: about 1.1 GB | from `file.open` (whole: the first query) to the next data change |
| 3 | Decoded columns (`State.columns`): the segments' words copied out of the backup (`Packed`, about the compressed size), the data id → code table (4 bytes per id), the dictionary (`Vec<CellValue>`: 32 bytes per distinct value plus text). Since 2026-12-23 a column of 262,144 values or more keeps its values as the file does, read when a query needs one ([below](#values-read-when-a-query-needs-them)) | 10 M: 6 fact columns about 100 MB; `ClientKey` (1 M distinct) alone about 60 MB | until the next data change |
| 3a | `Codes::plain`: one code per row, unpacked once when an evaluator path needs it | 4 bytes per row (10 M: 40 MB per column) | with the column |
| 3b | Per-column derived tables: dictionary tables (value index, numbers, ranks, Currency and whole-number values) and row tables (rows per code, first rows) | 40–90 bytes per distinct value; since 2026-12-24 the value index takes 6 to 12 of them, over 200 for a text before | with the column; `dax.clear_cache` drops the row tables |
| 4 | Relationship indexes (`RelIndexes`): a code map per relationship end; since 2026-12-23 counted, and no longer holding its columns | 4 bytes per code of the many side's key | kept by warm queries and `dax.clear_cache` |
| 5 | Storage-engine caches (`Store`): grouped scans, lookup tables, `ALL` tables, kept `SUMMARIZECOLUMNS` tables, iterator results, `RANKX` values | at most 2 GiB of grouped scans (emptied beyond), 40 M kept cells | between queries, until `dax.clear_cache` or a change |
| 6 | Report-derived aggregations: pre-grouped copies of a fact; each holds its grain and value columns | at most 1 GiB per fact (100 M: 1.31 GB in all) | kept by `dax.clear_cache` |
| 7 | Viewer results (JSON per visual) | at most 20,000 results | between snapshots |
| 8 | One query's working set: the columns it reads (held by the evaluation), formula-engine tables (Q17 / Q18: one row per customer), grouped scans' states and routed rows, the answer's JSON | bounded by row visits (2 × 10^11) and combinations (50 M); by bytes under a query cap (lot 4) or the process' limit (lot 5) | the query |

At 100 M rows the peak is (1) about 0.9 GB, (2) about 1.1 GB, (3) about 1 GB of segments plus
the dictionaries of the 10 M customers, and (8) the formula engine's tables of Q17 and Q18
(the largest single item, `docs/history/storage-engine.md` "Beyond memory").

## What can be dropped

| Kind | Items | How it comes back | Cost to bring back (10 M) |
|---|---|---|---|
| **Recomputed** | storage caches (5), viewer results (7), row tables (3b), `Codes::plain` (3a), relationship indexes (4), aggregations (6) | the next query computes them again, as after `dax.clear_cache` | a few ms per grouped scan; aggregations: the background job (2.2 s) |
| **Re-read** | decoded columns (3) | decoded again from the backup. Decoding is deterministic: the same backup gives the same first-seen codes, so every cache keyed by column and code (5, 6) stays valid. Caches keyed by the column's identity (4) are rebuilt | 14 ms (`Montant`), 34 ms (`ClientKey`) |
| **Re-read from disk** | the backup (2) | from a temporary file, by positional reads; or decompressed again from the package part | a few positional reads per column (page cache: memory speed) |
| **Left in the file** (lot 2) | the package's `DataModel` part (1), under a budget | read from the package file when a save, a convert or a reopened store needs it | one sequential read (a save or convert reads it whole, as before) |

## Options

- **Lazy column decode.** Already the case: a column is decoded the first time a query reads it,
  and only the columns a query reads are decoded.
- **Evicting decoded columns under a budget** (LRU by bytes). A column a query holds is
  **pinned** by that reference (`Arc` count above the cache's own): the evaluator keeps each
  column it reads for the whole evaluation, so a column is never dropped under a running scan,
  and memory is freed only when nobody uses it. A re-read column gives the same codes, so cached
  results stay valid; caches that recognize a column by its address are purged with it, so they
  can neither serve stale data nor keep the evicted column alive.
- **Operating on compressed segments.** Already the case (`bicraft-scan` scans VertiPaq
  segments a block at a time). The leftover is `Codes::plain` (4 bytes per row), used by a few
  evaluator paths: it is dropped first, without dropping the column, when the column is not in
  use.
- **The backup on disk.** Memory-mapping it would be the obvious route, but every mmap crate
  (`memmap2`, `mmap-rs`) needs `unsafe` at the call site (the file may change under the map),
  and the workspace forbids `unsafe`. Positional reads (`FileExt::seek_read` on Windows,
  `read_exact_at` on Unix, both safe `std` APIs, already used by `bicraft-opc` to read large
  parts) read exactly a column's files: its `.idf` segments, `.idfmeta` and dictionary, a few MB
  at a time. Columns are copied out of the backup when decoded anyway, so a column read from the
  file costs one extra copy of its compressed bytes, and the OS page cache keeps hot files at
  memory speed without counting against the process.
- **Streaming decompression to the file.** `file.open` decompresses the whole `DataModel` in
  memory to read `metadata.sqlitedb`. A multi-threaded `DataModel` is a list of independent
  chunks that can be decoded a few at a time and appended to the file; a single-threaded one is
  one XPress9 session whose matches reach 4 MiB back, so it decodes through a sliding window.
  Then neither the backup nor its compressed part needs to be whole in memory (lot 2, with the
  package part left in the file).
- **Segments read on demand.** A column's segments become (file, offset, length, statistics)
  records; a scan reads the segments its predicates do not skip and keeps a bounded LRU of
  segments. That lifts the last per-column bound (one column must fit in the budget) but changes
  how kernels borrow columns (`Col<'_>` borrows the column for the scan): lot 3.
- **Spilling intermediate results.** The scan kernels' state is already bounded (512 MiB per
  grouped scan, radix partitions). The formula engine's tables of one row per group (`TOPN` over
  10 M customers) are the largest consumer at 100 M: a columnar result (one vector per column
  instead of one per row) and streaming when `max_rows` cuts the answer would bound them (lot 4).
- **What Analysis Services does** (public documentation only): VertiPaq is an in-memory engine.
  The server's `VertiPaqPagingPolicy` lets column data be paged to disk through the system's
  paging file when memory runs short (`VertiPaqMemoryLimit` sets where paging starts), and Power BI
  Premium's large semantic model format loads columns on demand on first use and evicts them under
  memory pressure. Lot 1 is the same idea at the level of whole columns, with an explicit budget
  instead of the operating system's paging.

## Plan

1. **Lot 1 (done, below): a memory budget.** `BICRAFT_MEMORY_BUDGET`, or `dax.memory {budget}`
   per session; default unlimited (nothing changes). Under a budget: the backup goes to a
   temporary file and its columns are read by positional reads; decoded columns are kept within
   the budget (LRU, pinned while a query uses them); storage caches are capped and dropped first;
   a column that cannot fit is refused with a clear error before it is read.
2. **Lot 2 (done, below): nothing whole at open.** Streaming XPress9 decompression from the
   package file to the temporary file; the `DataModel` part left in the file under a budget (as
   parts over 4 GiB already are); `metadata.sqlitedb` read from the file.
3. **Lot 3 (done, below): segments on demand.** Columns over half the budget scanned segment by
   segment from the file through a bounded cache of segments. Left: aggregations still hold their
   columns (pinned while they exist), and a column's values (its dictionary) must fit.
4. **Lot 4 (done, below): one query's memory by bytes.** A per-query cap (the budget by default);
   big allocations reserved before they are made, large tables counted while they live; `TOPN`
   over a large grouping and `ORDER BY` cut by `max_rows` block by block through a bounded heap;
   radix scans routed by windows of rows; what still does not fit refused with a clear error.
5. **Lot 5 (done, below): a guaranteed ceiling.** `BICRAFT_MEMORY_LIMIT`: one pool for the process,
   every big allocation reserved against it first; eviction (own session, then the others), then
   a clean refusal; fair shares between running queries; background builds yield.
6. **Groupings by ranges (done, below).** A `TOPN` or a cut `ORDER BY` over a grouping whose scan
   states do not fit goes a range of groups at a time, one bounded scan per range, through the
   same bounded heap; refused only when one group's range cannot fit.

## Lot 1: the memory budget

### Setting

- `BICRAFT_MEMORY_BUDGET`: bytes, with an optional `K`, `M`, `G` or `T` suffix (binary: `300M` is
  300 MiB); `0`, `unlimited` or unset: no budget. Read once per process through `bicraft-env`.
  An unreadable value is ignored (no budget) rather than refusing to start.
- `dax.memory {budget?}`: sets the budget for the session (a number of bytes, a string with a
  suffix, or `null` for the process default) and reports what the session holds (below).
- The secured states of View as and of a server's model roles (one per set of rows the roles keep,
  up to 32, `crates/engine/src/preview_rls.rs`) keep their filtered copies of the secured columns
  apart from the counted columns; together they hold at most a quarter of the budget, the least
  recently used dropped first. `dax.memory` reports them under `secured {states, bytes, builds,
  evictions}`.
- The answers of the visuals, shared by a session's callers (`crates/engine/src/preview_answers.rs`), hold at
  most a quarter of the budget, 256 MiB without one or when that is less; the least recently used go
  first. Under a memory limit they are reserved in the process' pool and give way like the rest.
  `dax.memory` reports them under `answers {kept, bytes, window_bytes}` (the last: the whole results kept for
  the windows a reader scrolls through, 256 MiB at most for a session, or a larger one alone, up to 1 GiB; the first to go
  under a memory limit).
- `BICRAFT_SPILL_DIR`: where the backup's temporary file goes, and those of a large save or refresh (default: the system's temporary
  folder). On Linux, a `/tmp` mounted as `tmpfs` lives in memory: point this at a disk folder.

### What it bounds

**Counted** memory is what the session keeps between queries: decoded columns (segments, id
table, dictionary, `Codes::plain`, derived tables) and the storage engine's caches (grouped
scans and kept tables). After each column read and at the end of each evaluation, while counted
memory exceeds the budget, in this order:

1. the storage engine's caches are held to an eighth of the budget, their largest results going
   first (recomputed by the next query); what stays is dropped last (see "Re-reads below the
   working set");
2. columns not used by a running evaluation drop their `Codes::plain` copy;
3. then the values read from their dictionaries and the numbers made of them
   ([below](#values-read-when-a-query-needs-them));
4. columns not in use are evicted (least recently used first until lot 5; see "Re-reads below the
   working set" for the order now), with the relationship-index entries that recognize them by
   address (rebuilt on next use).

Not counted: the package (1), the running query's own tables (8), aggregations' own tables
(capped instead at a quarter of the budget per fact, at most 1 GiB), and the viewer results
(small, and count-limited). The relationships' code maps are counted since 2026-12-23, and keep at most
an eighth of the budget.

**A column that cannot fit** is refused with a clear error naming it, its size and the budget,
before any of it is read (its size estimated from its files in the backup: segments plus
dictionary), or after decoding when its decoded size is over the budget. The query fails cleanly;
the session keeps working. **One query's working set** (the columns it reads together) may exceed
the budget: they are all pinned while it runs and released at its end. The budget therefore
bounds what is kept and each column a query reads, not the peak of one query (lots 3 and 4).

**The backup under a budget** is written to a temporary file (`bicraft-backup-<pid>-<n>.abf`)
once the first query over it is answered: by the session's background work (a thread started
after the answer is sent, as for aggregation jobs), else at the start of the next evaluation, so
the first answer does not wait for the write (at 10 M rows writing 109 MB took about 120 ms on
Windows, which doubled the start time when done before the answer). Reads go on while the file is
written; only the switch takes a lock, and every holder of the store (an aggregation job's
included) switches with it. Columns are then read from the file by positional reads. The file is
removed with the last store holding it: on Windows it is opened delete-on-close (the system
removes it even after a crash), on Unix it is unlinked as soon as it is written. A file that
cannot be written leaves the backup in memory (still correct; `dax.memory` reports the error).

Not under the budget: tables loaded from partitions (M queries, DAX literal tables) and BIcraft's
own data snapshot, which have no backup to read a column from again; they stay in memory as
before.

### What it does not change

- Results: eviction only drops what is computed again from the same data, and a re-read column
  gives the same codes; caches keyed by address are purged with it (tests below).
- The default: without a budget no file is written, nothing is evicted, and the only new work is
  one comparison per column read and per evaluation.

### Tests

`crates/engine/src/memory_budget_tests.rs`, on a star of our own (6,000-row fact, 50-row
dimension, a relationship) saved as a PBIX by BIcraft:

- `answers_under_a_tiny_budget_are_the_answers_without_one`: nine queries (sums, distinct counts,
  groupings through the relationship, `CALCULATE` filters, `TOPN`, `SUMX` with `RELATED`,
  `FILTER`) under a budget of 1.25 × the largest column, three rounds with `dax.clear_cache`
  between them, equal to a session without a budget; columns were evicted, the kept columns stay
  under the budget, the backup is in its file, moved by background work after the first answer.
- `an_evicted_column_is_not_kept_alive_and_comes_back_the_same`: weak references to every column
  read; a one-byte budget evicts them all and none survives (the relationship indexes let go of
  them), then the same answers under a large budget.
- `a_column_over_the_budget_is_refused_and_the_session_goes_on`: a 1 KiB budget gives an error
  naming the column and the budget; without a budget the same session answers.
- `a_spilled_backup_reads_the_same_columns_and_its_file_goes_with_it`: every column read from the
  file equals the one read from memory (values and codes); clones share the file; the folder is
  empty once the last store is dropped.
- `bad_budgets_are_refused`, and the parser's unit test (`300M`, `2g`, `64KiB`, `0`,
  `unlimited`, overflow, garbage).

### Measured (2026-10-25, Windows, release, engine bench files)

**Same answers.** The 22 bench queries run twice in one session (`bicraft-cli run`, 44 answers)
under each budget, compared with a session without one: **0 differences** at every budget.

| Rows | Budget | Evictions | Kept at the end (columns + caches) | Largest single query's working set | Backup |
|---|---|---:|---:|---:|---|
| 1 M | none | 0 | 23.5 MB | | 16.4 MB in memory |
| 1 M | 16 MiB | 67 (and 23 unpacked copies, 4 cache drops) | 14.7 MB | 21.5 MB | file |
| 1 M | 8 MiB | | | | refused: `Ventes[Montant]` needs 8.4 MB |
| 10 M | none | 0 | 146 MB (121 MB of columns) | | 109 MB in memory |
| 10 M | 300 or 150 MiB | 0 (it fits) | 146 MB | | file |
| 10 M | 80 MiB | 73 | 65 MB | 121 MB | file |
| 10 M | 60 MiB | 117 | 52 MB | 114 MB | file |

**Time and process peak** (`engine-bench bicraft` on the 10 M file, one round each, 22/22 identical
to Desktop):

| Budget | Peak working set | Start (median) |
|---|---:|---|
| none | 526 MB | 0.114 s |
| 300 MiB | 424 MB | 0.125 s |
| 80 MiB | 390 MB | 0.121 s |

- The peak drops by the backup (−100 MB). Under 80 MiB, Q17 (the table by customer) re-reads
  `ClientKey` on each warm run (96 → 238 ms); the other warm and cold times are within noise.
- The rest of the peak under a budget: the package's `DataModel` part (91 MB) and the whole
  backup decompressed by `file.open` until it moves to its file (109 MB) — lot 2 — and one
  query's working set (121 MB, Q17: `ClientKey` and its tables) — lots 3 and 4.
- Before the move was deferred to after the answer, the start median under a budget was 0.236 s.

### Left after lot 1

- `file.open` decompressed the whole `DataModel` and the package held the part: lot 2.
- A column larger than the budget was refused: lot 3.

## Lot 2: nothing whole at open

### What changes under a budget

- **The `DataModel` stays in the package file.** `file.open` reads the package with
  `Package::open_deferring(path, limits, ["DataModel"])` (`bicraft-opc`): the part is recorded
  like a part over 4 GiB (offset, sizes, CRC-32) and its bytes are not read. `Part::bytes()` reads
  it when a save, a convert or `table.import {dax}` needs the whole part (CRC checked; a file that
  changed under the package is an error, never other bytes), so saves and converts work as before
  (`write_model` now accepts a deferred part up to the 4 GiB part cap). Saves copy it from the file
  as they already copied parts over 4 GiB.
- **The backup is decompressed as a stream to its temporary file**
  (`bicraft_xpress9::decompress_datamodel_into`), then the model and the column index are read
  from the file by positional reads (`bicraft_pbix::backup_index_at`: header page, virtual
  directory, BackupLog, `metadata.sqlitedb`). The store opened this way is handed to the first query
  (`seed_store`), whose backup is already in its file: nothing moves after the answer. A store
  opened later (after a save, a budget set after the open) streams the same way; a PBIP
  `cache.abf` too.
- **The decoder runs in three stages at once.** A thread reads the part 8 MiB of compressed bytes
  ahead; the workers decode jobs of about 1 MiB from one piece into the next (no pause between
  pieces: a piece's plan carries the XPress9 session state, signature, block numbering and first
  byte, to the next, `dec_fast::plan_from`), at most 2 × threads jobs ahead of the calling thread,
  which finalises them in order against the 4 MiB window; three threads write the finished jobs
  at their offsets (positional writes, so their order does not matter). Memory held: two pieces,
  the jobs in flight, the window and 8 queued jobs, whatever the part's size (at 10 M about
  60 MB, against 91 MB of part and 109 MB of backup before). The bytes and errors are the whole-part
  decoder's: when the fast path cannot vouch for a piece, the part is read again from the start by
  the reference streaming decoder, which overwrites the same offsets.
- **The temporary file** is created delete-on-close and `FILE_ATTRIBUTE_TEMPORARY` on Windows (the
  cache manager keeps it in memory rather than writing it out when it can), unlinked at once on
  Unix, and removed on every error path (the file is owned by the store being built: an error
  drops it).
- Without a budget nothing changes: the whole part in memory, the parallel decode, the backup
  handed to the first query.

### Tests

`crates/xpress9/src/stream.rs`: the streamed decode equals the whole-part decoder for the Exact
and Fast single-threaded layouts and the multithreaded layout, at 1 and 4 threads, pieces from 1
byte to 64 MiB; same errors for truncated and corrupted parts; limits refused from the declared
sizes; a sink error stops the decode and is returned. `crates/opc`: parts deferred by choice read
back and write the same archive; a changed file is an error. `crates/engine/src/memory_budget_tests.rs`:

- `a_budget_at_open_streams_the_backup_to_its_file_and_answers_the_same`: budget set before
  `file.open`, the part deferred, the nine answers equal twice, backup in its file, a model edit
  saved (the part read from the file) and reopened with the same answers, the spill folder empty
  once the session is dropped.
- `a_streamed_backup_reads_the_same_columns_and_errors_leave_no_file`: every column equal to the
  in-memory store's; corrupted, truncated, garbage and over-the-limit parts and a missing folder
  are errors that leave no file.
- `a_broken_datamodel_under_a_budget_fails_cleanly`: a corrupted `DataModel` opened under a budget
  reports a model error as without one, queries fail, no file left.
- `bench_queries_under_budgets_equal_the_unlimited_answers` (ignored, local bench data): the 22
  bench queries twice per session under each budget, set before `file.open`, against a session
  without a budget.

### Measured (2026-10-25, Windows, release, engine bench files)

**Same answers:** 22 queries × 2 per session at 10 M under 300 / 150 / 80 / 60 MiB: 0 differences.

| Rows | Budget | Peak working set | `file.open` (fresh) |
|---|---|---:|---:|
| 10 M | none | 520 MiB | 0.055 s |
| 10 M | 300 MiB | 333 MiB (lot 1: 404 MiB) | 0.105 s |
| 10 M | 80 MiB | 306 MiB (lot 1: 372 MiB) | 0.103 s |
| 1 M | none | 75 MiB | 0.025 s |
| 1 M | 16 MiB | 47 MiB | 0.035 s |

- 22/22 identical to Desktop in every run.
- The default path is unchanged (start within noise).
- Under a budget the start pays the streaming (0.105 s against 0.055 s at 10 M): the stream decodes
  at about 80 ms for 109 MB (null sink), the whole-part decoder at 55–60 ms; the rest is writing
  the file. Lot 1 deferred its write after the first answer but held part and backup; lot 2
  trades about 50 ms of start for about 70 MiB less peak.
- Under 16 MiB at 1 M and 80 MiB at 10 M, Q17 re-reads `ClientKey` on every warm run (warm 38 ms
  at 1 M): the budget is below that query's working set.

## Lot 3: segments on demand

### What changes under a budget

- **Columns read segment by segment.** A column is read segment by segment when its files
  (segments and dictionary) are over half the budget, and also when it was read whole and its
  decoded size (segments, id table, values) turns out to be over the budget. The reader is
  `VertipaqStore::column_lazy` in `crates/engine/src/preview_store_lazy.rs`. Such a column keeps:
  - its values;
  - its data id → code table;
  - for each segment, its rows, its exact id range and its statistics (`bicraft_scan::SegStats`).

  The segments' data is read from the backup when a scan reaches them.
  `bicraft_vertipaq::idf::locate_idf` finds where each segment's blocks are without reading the
  column: it reads the size words of the `.idf` by positional reads and makes the same checks as
  `split_idf`.
- **First read of such a column.** Its segments are read once, in batches of at most half the
  budget (several segments at a time, on the pool). Each batch gives the segments' statistics and
  their first-seen data ids; a bitmap of the ids already met carries from one batch to the next.
  Then the batch is dropped.
  - The codes are the ones the column gets when read whole (same first-seen order).
  - So every cache keyed by column and code stays valid.
- **Scans read segments through the session's segment cache** (`bicraft_scan::lazy`: one `Lazy`
  per column, one `SegCache` per session).
  - `Packed` reads a segment's data through a single accessor: from the column, or through
    `Lazy::get`. So every kernel and every evaluator path works unchanged.
  - Each thread remembers its last segment without keeping it alive (a scan reads a segment's
    rows in a row).
  - The cache keeps at most half the budget, least recently used out first (scan-resistant
    since "Re-reads below the working set").
  - A segment a scan holds stays alive through its `Arc`: eviction drops only the cache's
    reference.
  - Each column read on demand has an identity of its own. A column read again gets a new
    identity, so no segment of an earlier read is ever served. A dropped or evicted column removes
    its segments from the cache.
- **Budget accounting.**
  - The segment cache's bytes (at most half the budget) are set apart (since "Re-reads below
    the working set": only up to an eighth of the budget; above that it keeps what the columns
    leave).
  - The decoded columns share the rest, LRU as in lot 1.
  - Storage caches are still dropped first.
  - The segment cache is no longer dropped: it is shrunk to what the columns leave.
- **Never a wrong answer from a failed read.** A segment that cannot be read is counted
  (`load_failures`) and reads as blank ids. `dax.evaluate` and the viewer compare the count before
  and after each evaluation. If it moved, the evaluation fails with "a column segment could not be
  read from the backup's temporary file", and the storage caches are dropped.
- **Clear refusals, never an allocation that cannot fit.**
  - A dictionary file over the budget is refused before it is read.
  - A segment over half the budget is refused before any segment is read: `column 'T'[C]: a
    segment needs 2.5 MB, over what the memory budget leaves for one segment (2.0 MB; ...)`.
  - Values and id table over the budget are refused after reading.
  - The error is not kept: the same session answers under a larger budget.
- **Reporting.** `dax.memory` reports:
  - `lazy_columns`, `lazy_reads`;
  - `segment_cache {bytes, cap, segments, loads, hits, evictions}`;
  - `segment_load_failures`.

### Tests

`crates/scan/src/lazy.rs`:
- A column read on demand gives the same results as the column in memory, for several segment
  sizes: codes, ids, counts, runs, id sums, and grouped filtered scans on 4 threads.
- The cache keeps to its bound, and evicted segments come back the same.
- A dropped column's segments leave the cache; a column read again reads its segments again.
- A failed read is counted, reads as blank, and is not kept.

`crates/engine/src/memory_budget_tests.rs`:

- `a_column_read_segment_by_segment_gives_the_same_codes`: every column read segment by segment,
  from memory and from the file, has the same values, codes and blank flag as when read whole. A
  segment over the room left is refused before it is read.
- `answers_with_columns_read_segment_by_segment_are_the_same`:
  - seven queries run three rounds, with `dax.clear_cache` between rounds, under a budget where
    the largest column is read segment by segment;
  - the answers equal those without a budget;
  - a one-byte budget then evicts every column, and the segment cache empties;
  - after that, the same answers again.
- `a_budget_below_one_segment_is_a_clear_error`, with a 64-byte budget:
  - every query is refused with a message naming the budget;
  - nothing is kept;
  - the session answers once the budget is lifted;
  - the spill folder is empty.
- The bench differential (above), at budgets down to below one segment.

### Measured (2026-10-25, Windows, release, engine bench files)

**Same answers.** 22 queries × 2 per session, against a session without a budget:

| Rows | Budget | Differences | Refused (of 44) | Time for the 44 answers | Columns read segment by segment |
|---|---|---:|---:|---:|---:|
| 1 M | 16 MiB | 0 | 0 | 0.21 s (none: 0.12 s) | 0 |
| 1 M | 8 / 6 MiB | 0 | 0 (lot 1 at 8 MiB: refused) | 1.3 s | `Montant` |
| 1 M | 4 MiB | 0 | 40: a 2.5 MB segment over the 2 MiB room | | |
| 10 M | 300 / 80 MiB | 0 | 0 | 0.5 / 1.0 s (none: 0.49 s) | 0 |
| 10 M | 50 MiB | 0 | 0 (lot 1: `ClientKey`, 54.7 MB decoded, refused) | 4.0 s | 1 |
| 10 M | 30 MiB | 0 | 0 | 4.7 s | 2 |
| 10 M | 16 MiB | 0 | 8 (Q06, Q07, Q17, Q18: `ClientKey`'s 1 M values and id table need 26.7 MB) | 10.3 s | 3 |

- No answer differs at any budget.
- What does not fit is refused with a clear error, never with an out-of-memory.
- The largest decoded column at 10 M is `ClientKey`, 54.7 MB with its tables. Every budget down
  to 30 MiB answers all 22 queries.

**Time and process peak** (`engine-bench bicraft`, one round each, 22/22 identical to Desktop):

| Rows | Budget | Peak working set |
|---|---|---:|
| 10 M | none | 527 MiB |
| 10 M | 300 MiB | 331 MiB |
| 10 M | 80 MiB | 303 MiB |
| 10 M | 50 MiB | 268 MiB |
| 10 M | 30 MiB | 260 MiB |
| 1 M | none | 75 MiB |
| 1 M | 16 MiB | 47 MiB |
| 1 M | 8 MiB | 71 MiB |

- The default path is unchanged.
- **Below the working set, answers stay correct but are much slower.**
  - At 50 and 30 MiB at 10 M, the queries over `ProduitKey` and `Montant` take 120–160 ms, warm
    and cold, against a few ms without a budget.
  - The reason: the columns these queries need together do not fit, so each query reads one of
    them again in a full pass (every segment read, first-seen ids, values decoded).
  - The peak still holds one query's working set (Q17's table by customer) and the transient
    decoded segments of the scan's threads.
  - At 1 M under 8 MiB, `Montant`'s values (6 MB) leave little room for the other columns.
  - These budgets trade time for memory. Above the working set (80 MiB at 10 M, 16 MiB at 1 M),
    nothing is slower than with lot 2.

### Extrapolation to 100 M rows (not regenerated for this work)

At 100 M rows:
- the backup is about 1.1 GB and the part about 0.9 GB;
- `ClientKey` has 10 M distinct values;
- fact segments hold 1 M rows: about 2.5 MB each for the 20-bit columns, 100 segments per column.

Expected behaviour:
- **Open under a budget.** Streamed at the 10 M rate (about 1.1 GB/s), so about 1 s for 1.1 GB. It
  holds about 60 MB instead of part + backup (2 GB). Without a budget: about 0.6 s, as now.
- **Peak under a budget.**
  - Lot 1 measured 5.4 GB at 100 M without a budget.
  - Lot 2 removes the part and the backup (about 2 GB).
  - The decoded columns follow the budget.
  - What remains is one query's working set: Q17 and Q18's formula-engine tables by customer
    (10 M rows, the largest item, lot 4), plus `ClientKey`'s values and id table, about 270 MB
    (10 M × 27 bytes), which must fit.
- **Budgets.**
  - About 1–2 GB should answer the 22 queries at the speed of an unbounded session (above the
    working set, like 80 MiB at 10 M).
  - About 300–500 MB should still answer them all, much more slowly (like 30 MiB at 10 M).
  - Under about 280 MB, `ClientKey`'s values do not fit: Q06, Q07, Q17 and Q18 are refused
    cleanly.
  - Under 5 MB (two segments), every fact column is refused.
- To be measured at the next milestone, once the 100 M data is regenerated.

### Left after lot 3

- One query's formula-engine tables were bounded by row visits, not by bytes (lot 4, below).
- A column's values (its dictionary) must fit in memory. Possible fixes:
  - a high-cardinality column could keep its values on disk (sorted dictionaries read by range);
  - an affine column could skip them.
- Aggregations still hold their columns (pinned while they exist).
- Under a budget below the working set, two changes would cut the re-reads (the first done in
  "Re-reads below the working set", the second in part):
  - a scan-resistant segment cache (under LRU, repeated scans larger than the cache get no hits);
  - keeping the results of the first pass over a read-on-demand column.

## Lot 4: one query's memory

### Setting

- `dax.memory {query_budget}` (bytes, a string with a suffix, `0` for no cap, `null` for the
  process default) or `BICRAFT_QUERY_BUDGET`; **by default the memory budget** (no budget: no
  cap, nothing counted). `dax.memory` reports `query {cap, cap_source, last_peak_bytes,
  peak_bytes, refused}`.
- So under a budget B the session keeps at most about B between queries, and one query's own
  working memory is held to B as well.

### What it counts

One evaluation's formula-engine memory (`crates/engine/src/preview_eval_mem.rs`), by bytes:

- **Reserved before it is allocated**, where the size is known first:
  - a grouping's combinations (4 bytes per code, now one flat vector instead of a vector per
    combination: a grouping by customer held 10 M small vectors at 100 M rows);
  - the value vectors of a `SUMMARIZECOLUMNS` and its rows, by blocks of 4,096 before they are
    built;
  - each grouped scan's states: the workers' sinks, a `SumScan`'s words and sorted rows, the
    ordered float sums' per-morsel states, and the radix path's routed rows and partitions;
  - row masks, the visible rows of a table, the rows of a table materialized as values;
  - `ORDER BY` keys and order, and the answer's rows (kept until the query ends);
  - `TOPN`'s heap, its blocks and its candidates (below).
- **Counted when built**: every table an expression returns, when over 256 KiB, is held by the
  meter through a weak reference (by address, once) and released when its last reference goes.
  Nothing big is allocated between building it and counting it.
- A grouped scan's result kept in the storage cache is charged to the query until it ends, then
  counted with what the session keeps.

Over the cap the query fails with an error naming the part and the cap, before the allocation:
`the query needs more memory than its cap: the grouped scan of a Sum (999961 groups) needs
84.8 MB with 3.8 MB already held by its other tables, over the query's cap of 80.0 MB
(dax.memory query_budget, BICRAFT_QUERY_BUDGET, or the memory budget)`. The charges are dropped
with the evaluation, so nothing stays reserved, and the session answers the next query.

### Strategies that keep the answer exact in less memory

- **`TOPN` over a large grouping, block by block** (`grouping_top_blocks`). When every group's
  values would not fit in what the cap leaves (or when computing them is refused there), the
  grouped scans are computed once and held, then the groups go by blocks of at most a quarter of
  the room: each block's values are read from the scans and offered to a bounded heap of the
  best `n` keys (all keys, in their directions). A group after the heap's worst is never in the
  result (the bound only gets stricter), so only candidates are kept, pruned as they grow. The
  final selection is the whole path's: every key, ties by position, the rows tying with the
  last kept. Memory: the heap and the candidates (about `n` rows) plus one block, instead of
  one value per group and item.
- **`ORDER BY` cut by `max_rows`.** Under a cap, `EVALUATE SUMMARIZECOLUMNS(...) ORDER BY ...`
  whose keys are its group-by columns or items is answered by the same selection with the
  position breaking ties (exactly `max_rows` rows), and `row_count` the whole grouping's.
  Skipped when a column's type would be read from the rows left out.
- **Radix scans by windows of rows** (`bicraft_scan::scan_groups_within`). A high-cardinality
  grouped scan routes (group, payload) pairs to partitions before aggregating them: 8 to 16
  bytes per selected row, 1.6 GB at 100 M rows. Under a cap, the rows go by windows of whole
  morsels (three quarters of what the cap leaves beside the states); the partitions' states carry
  from one window to the next. The sinks are order-insensitive, so the result is the same.
- **Fewer scan threads** when their states would not fit (`Engine::scan_threads`).

A grouped scan holds one state per group (24 bytes per customer for a sum, and the join of its
partitions doubles it for a moment). Under lot 4 alone a grouping whose states did not fit was
refused; a `TOPN` or a cut `ORDER BY` over it now goes by ranges of groups ("Groupings by
ranges", below).

### Tests

- `preview_eval_mem.rs`: charges released when dropped, refusals name the part and the cap,
  held tables counted once while they live, small tables not counted, a table over the cap
  refused, no cap no counting; under a pool's limit: charges in the pool, refusals saying so, the
  session asked for what is missing, background charges in their class without a ticket.
- `preview_eval_mem_tests.rs` (the bench star in memory, 30,000 rows, 3,000 customers, dirty and
  clean data, compressed and plain columns):
  - `topn_over_a_grouping_under_small_caps_gives_the_same_rows`: 36 `TOPN` shapes (ties,
    directions, several keys, `n` around the row count, filters, `IGNORE`, Desktop's variable
    form, 24 random ones) under caps of 24 K to 64 M: every answer equals the uncapped one or is
    a clean refusal; the block path ran; the same answers once the cap is lifted.
  - `an_order_by_cut_by_max_rows_is_selected_under_a_cap_with_the_same_answer`: five shapes,
    `max_rows` 1 to 1 M, three caps: same rows, `row_count` and `truncated`.
  - `a_query_over_its_cap_is_refused_and_the_session_goes_on`: refusals naming the cap, the
    counter, then the same answers under a larger cap and without one.
  - `bad_query_budgets_are_refused`.
- `crates/scan/src/tests.rs`: the windowed radix path equals the one-thread scan for sums,
  first rows and counts at windows from one morsel to unbounded.
- The bench differentials (below).

### Measured: same answers (2026-10-25, Windows, release, engine bench files)

The 22 bench queries twice in one session under each budget (the query cap following it),
against a session without one (`bench_queries_under_budgets_equal_the_unlimited_answers`):

| Rows | Budget = query cap | Differences | Refused (of 44) | 44 answers (none: 0.34 s at 10 M, 0.11 s at 1 M) |
|---|---|---:|---:|---:|
| 10 M | 300 MiB | 0 | 0 | 0.39 s |
| 10 M | 80 MiB | 0 | 0 | 0.97 s |
| 10 M | 50 / 30 MiB | 0 | 2: Q17's grouped scan (1 M customers) needs 46.8 MB | 2.3 / 4.3 s |
| 1 M | 16 MiB | 0 | 0 | 0.20 s |
| 1 M | 8 / 6 MiB | 0 | 0 | 1.3 s |

- No answer differs. The query cap refuses only Q17 below about 55 MiB at 10 M: its sum by
  customer holds 24 bytes per customer, twice while the partitions are joined (lot 3 answered
  there by going over the budget). The `TOPN` above it goes block by block.
- Before the windowed radix path, Q17's scan needed 198 MB at 10 M (its routed rows: 16 bytes per
  sales row) and was refused at 80 MiB.

## Lot 5: a guaranteed ceiling

### Setting and semantics

- `BICRAFT_MEMORY_LIMIT` (bytes, same suffixes; `0` or `unlimited`: no limit, nothing counted).
  One limit for the process (`bicraft_mem::global`); a host embedding BIcraft may set it with
  `bicraft_mem::set_limit`; without one, a library user has no limit.
- **Unset, the limit follows the machine (2026-12-24, G506).** `bicraft-cli` and the desktop app take
  three quarters of the memory the process may use (`bicraft_mem::follow_system`): the least of the
  machine's memory and of the limits of its own cgroup and of those above it (v1 and v2, so a systemd
  slice or a container counts); on Windows and macOS too since 2026-12-29
  ([the numbers of each system](#the-numbers-of-each-system)). Under this limit a session has its budget and every reservation
  below, but the backup stays compressed where it is (`Memory::spills`): a file opens as fast as
  without a limit and holds as little. A model whose decompressed backup is at most a sixty-fourth of
  the limit is not counted (`Memory::weigh`): its queries stay far under it, and the shortest warm ones
  keep the few tenths of a millisecond that counting takes. Only a project's `cache.abf` over an eighth of the budget, which
  would be decompressed whole, goes to a temporary file.
- **It follows what the other programs leave (2026-12-29, [G1068](gaps-done.md#g1068-the-new-engine-on-a-small-computer-2026-12-29-closed-2027-01-01)).** Three quarters of what the process may hold *now*
  (`bicraft_mem::holdable_bytes`): what it holds, and what is left for it, the least of the memory the machine has available
  (`MemAvailable`, its free swap space with it) and of what each cgroup above it has left, the pages of files it would give back
  counted as left; never more than the memory of the machine, its container or `ulimit -v`, never less than a sixteenth of it. It is
  looked at again at most ten times a second, as queries start and reservations are made (`Pool::follow`). On a computer where other
  programs hold half of the memory, a question or a save that would end the process is refused, or keeps less, instead. A limit
  someone sets does not move, nor a server's.
- **What grows beside memory that is not counted looks at the real one** (`bicraft_mem::fits_in_fact`): the values of a
  calculated column as they are made, the rows of a calculated table, a new `DataModel`. A thirty-second is left for the system.
- <a id="the-numbers-of-each-system"></a>**The numbers of each system (2026-12-29, [G1120](../gaps-open.md#g1120-the-limit-that-follows-the-machine-on-a-real-windows-and-a-real-mac-2026-12-29)).** The rules
  are the same code; only the numbers differ (`crates/mem/src/machine.rs`, `memory_seen` for Linux):

  | Number | Linux | Windows | macOS |
  |---|---|---|---|
  | What the process may use at most | the least of `MemTotal`, each cgroup's limit and `ulimit -v` | the least of the physical memory (`ullTotalPhys`) and of what the system, or this process when that is less, may commit (`ullTotalPageFile`) | the physical memory (`hw.memsize`) |
  | What is left for it | the least of `MemAvailable` with `SwapFree`, and of what each cgroup has left | what is available (`ullAvailPhys`) with the size of the page files, up to what the process may still commit (`ullAvailPageFile`) | the physical memory less what is used (`internal - purgeable + wired + compressor` pages of `host_statistics64`: free pages, those of files and those that can be purged are left, the compressed ones are not), a quarter of what the other programs hold uncompressed (estimated: half of it compressed to half its size), and the free part of the swap files (`vm.swapusage`) |
  | What the process holds | `RssAnon` | what it committed (`PagefileUsage`) | its resident memory (`task_info`) |
  | Read by | the files of `/proc` and `/sys/fs/cgroup` | `winsafe` ([`GlobalMemoryStatusEx`](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/ns-sysinfoapi-memorystatusex)), `memory-stats` | `sysinfo`, `memory-stats` |

  On Windows and macOS nothing asks the allocator to give back what it keeps, so what the process holds as a question begins, its window and
  graphics driver included, takes no room of that question. `cargo run -p bicraft-mem --example memory_seen -- 1G` prints the numbers of the
  machine it runs on, and the limit, before, while and after it holds 1 GB.
- **Under a limit there is always a budget**: the session's (or `BICRAFT_MEMORY_BUDGET`), never
  more than the limit, and half of it by default. Everything lots 1 to 4 do under a budget
  follows (backup in a temporary file, LRU columns, segments on demand, the query cap).
- **What is counted** (crate `bicraft-mem`, a foundation crate every layer may use): every big
  allocation reserves its bytes in the pool before it is made, in four classes:

  | Class | What | When |
  |---|---|---|
  | kept | decoded columns (reserved from their file size before they are read, then their decoded size, or the column is refused), the segment cache, the storage caches, the aggregations' tables | while the session keeps them |
  | query | everything lot 4 counts: groupings, value vectors, scan states and routed rows, masks, materialized tables, sort keys, answer rows, a scan's result until the query ends | while the query runs |
  | background | an aggregation job's columns and scans | while it builds |
  | io | since 2026-12-24, what a save or a refresh holds: what reading the stored part takes (never its backup, but for a part the block reader does not take), a table's rows as they load (refused from the first sixteenth of a CSV file when the whole cannot fit), what encoding each table takes, then its files in the place of its rows, and the new part, for which only the files over 32 MiB make room as they are written, the allocator keeping the others (`crates/engine/src/write_memory.rs`) | until the file is written |
  | io | the streamed decompression's buffers (pieces, jobs, window: fewer threads and smaller pieces when they would not fit, then the lean reference decoder) | while the stored data is decompressed |

- **Admission.** A reservation that does not fit asks the caller's own session to free what it
  keeps (storage caches, least recently used columns no query holds, segments), then every
  other session (`bicraft_mem::Evictor`, which never waits for a busy session), then is refused:
  the query fails with an error naming what needed the memory and the limit (`... needs 24.0 MB,
  over the memory limit of 150.0 MB (131.2 MB already reserved; BICRAFT_MEMORY_LIMIT)`). Nothing
  stays reserved by a refused query; its session goes on.
- **Fair shares.** Each running query (one `QueryTicket` per evaluation) may hold what the limit
  leaves after the kept data, the background builds and the buffers, divided by the queries
  running at that moment; alone, all of it. A query over its share is refused (`over this query's
  share of the memory limit (... with 2 queries running)`), after the evictions.
- **Served first (2026-12-28, G961).** A query, or a visual, refused while others ran is asked again in its turn (`bicraft_mem::Pool::first`,
  `State::served_first`), one at a time: it lets go of all it held, waits until nobody else is served first, then may hold
  what the limit leaves, while the others share a quarter of it. What it still lacks it waits for, as the others end or are refused in their turn. It is refused in the end only where it would be alone, or when its time is over or its caller gone. Whoever waits for this turn holds nothing, and a query inside of another does not wait. One may hold something and wait for what another makes for both ([made once](web-deployment.md#concurrency-on-one-workspace)): when the one served first lacks room (`Pool::first_lacks_room`), it waits no longer and makes its own, so that nobody waits for one who waits (2026-12-29, G1154).
- **What is really held (2026-12-28, G961; in every program since 2026-12-31, G1089).** The evaluations are watched (`Watch`): what the process holds beyond what is reserved
  takes room of the limit too, past a quarter of it, counted once for all: the anonymous memory of the process, without what it held before the first question. A save or a refresh on one's own computer looks at the real memory instead (`fits_in_fact`).
  A refusal says both: `(55.5 MB already reserved, 43.8 MB more held by the program; BICRAFT_MEMORY_LIMIT)`. It is looked at every 5 ms, and before
  8 MiB or more are reserved. When it is in the way, every thread first gives back what the allocator keeps of what was freed.
- **A refused visual is asked again** after ten seconds, when a page is read again: others may have let go of
  what they held (`crates/engine/src/preview_answers.rs`, 2026-12-24). So is one refused for want of time, or shown without a total or an order
  there was no time for (2026-12-29, G1176): what it prepared is there for the next try. Refused for time again, it waits twice as long each time, up to some ten minutes, since each try takes all the time a visual may.
- **A write has the room of what sessions keep (2026-12-31, G1068).** While a file is saved or refreshed nothing begins in the background (`Pool::enter_write`): a job over the session's columns held them. The write waits up to a second for one that had begun, then has the columns, and
  the aggregations last. These hold none of the columns they were made of, which only the session keeps (`preview_eval_aggs.rs`).
- **Background work yields.** Aggregation jobs wait while any query of the pool runs, their
  reservations are admitted only under three quarters of the limit, and never get memory by
  eviction: a refused build is dropped (its queries use the fact).
- **Counted after the fact** (bounded by construction, never more than what was reserved for
  them): a column's decoded size above its file size is reserved right after decoding (or the
  column goes); a scan's result is moved from the query to the session at the end of the query.
- **Not counted: the fixed base.** The program and its thread stacks, the model's metadata and
  the session's own structures, the package's parts other than the `DataModel` (left in the
  file under a budget), BIcraft's own data snapshot and literal tables, the viewer's results,
  tables under 256 KiB, a scan worker's transient segment read from the
  file (one per worker), the allocator's overhead and fragmentation, and the MCP transport's copy
  of an answer (itself bounded by the reserved answer rows).
- **Recommended pod limit** = `BICRAFT_MEMORY_LIMIT` + the base margin measured below.
- `dax.memory` reports `limit {limit, reserved_bytes, peak_reserved_bytes, by_class, refused,
  evictions, running_queries, session_reserved_bytes, process_peak_bytes}` (`process_peak_bytes`:
  Linux's `VmHWM`; elsewhere `null`, measured from outside, as `engine-bench` does).

### Tests

- `crates/mem/src/lib.rs`: no limit, nothing counted; reservations counted until dropped,
  refusals change nothing; forced counts block further reservations until released; eviction
  local first, then the registered evictors, never for background work; fair shares between
  queries (alone, everything left; two, half each); eight threads reserving at once never pass
  the limit; the limit lifted and set again; the process peak read on Linux.
- `crates/engine/src/memory_limit_tests.rs`, sessions with a pool of their own (the process'
  limit would reach the other tests):
  - `answers_under_a_memory_limit_are_the_answers_without_one`: the nine star queries three
    rounds under a limit whose half holds the largest column: same answers, columns evicted, the
    pool's peak within the limit, nothing refused, no query memory left, everything released
    with the session, the spill folder empty.
  - `a_query_over_the_limit_is_refused_cleanly_and_the_session_goes_on`: a limit below one
    column: every query refused with a clear error, counters, no query memory left, then the
    same answers without a limit and under a workable one.
  - `two_sessions_share_one_limit`: two sessions on two threads, four rounds each, one pool:
    same answers, peak within the limit, nothing left, no file left.
  - `one_session_frees_what_it_keeps_for_another`: A keeps every column; under a limit just over
    them, B's columns evict A's; A answers again afterwards.
  - `background_work_waits_while_a_query_runs`, and background reservations under 3/4 of the
    limit.
  - `the_decompression_buffers_are_reserved_and_a_refusal_leaves_no_file`.
  - `bench_queries_under_limits_equal_the_unlimited_answers` (ignored, local bench data): the 22
    bench queries twice per session under each limit against a session without one; peak
    reservation within the limit, nothing left reserved.

### Measured (2026-10-25, Windows, release, engine bench files)

**Same answers, within the limit.** The 22 queries twice in one session whose pool has each
limit, against a session without one (`bench_queries_under_limits_equal_the_unlimited_answers`):

| Rows | Limit | Differences | Refused (of 44) | Peak reserved | Left reserved | 44 answers |
|---|---|---:|---:|---:|---:|---:|
| 10 M | 600 MB | 0 | 0 | 360 MB | 0 | 0.41 s |
| 10 M | 300 MB | 0 | 0 | 252 MB | 0 | 0.39 s |
| 10 M | 200 MB | 0 | 0 | 191 MB | 0 | 0.91 s |
| 10 M | 150 MB | 0 | 2 (Q17: its scan's 46.8 MB beside 115 MB kept and pinned) | 130 MB | 0 | 0.71 s |
| 1 M | 64 / 32 MB | 0 | 0 | 27 / 24 MB | 0 | 0.11 / 0.19 s |
| 1 M | 24 MB | 0 | 0 | 21 MB | 0 | 0.31 s |
| 1 M | 16 MB | 0 | 0 | 15.6 MB | 0 | 2.45 s |

- The pool's peak never passes the limit; nothing stays reserved after a session.
- Under 12 MB at 1 M, `ClientKey` (5.2 MB decoded) and `Montant` are refused cleanly; under
  8 MB a fact segment (2.5 MB) no longer fits (lot 3's rule).

**The process against the limit** (`engine-bench bicraft`, `BICRAFT_MEMORY_LIMIT` in the
environment of `bicraft-cli mcp`, aggregations off; peak working set of the warm session; 22/22
identical to Desktop in every run):

| Rows | Limit | Peak working set | Over the limit |
|---|---|---:|---:|
| 10 M | none | 483 MiB | |
| 10 M | 600 MB | 291 MiB | |
| 10 M | 300 MB | 229 MiB | |
| 10 M | 200 MB | 210 MiB | +20 MB |
| 10 M | 150 MB | 159 MiB | +17 MB |
| 1 M | none | 71 MiB | |
| 1 M | 64 MB | 46 MiB | |
| 1 M | 32 MB | 44 MiB | +14 MB |
| 1 M | 24 MB | 43 MiB | +21 MB |
| 1 M | 16 MB | 71 MiB | +58 MB |

- **The fixed base** is 15–25 MB at these sizes (the process, the model, the transport, the
  allocator). At the smallest limit (16 MB at 1 M) the peak is the unlimited one: the first read
  of a column segment by segment holds batches beside what is counted (lot 3 measured the same
  71 MiB at an 8 MiB budget). The pod limit recommended from this, `BICRAFT_MEMORY_LIMIT` + 64 MiB, was that of one asker; [since 2026-12-28](#what-a-server-holds-beyond-its-limit) it is the limit, half of it and 256 MiB, and a
  limit of at least a few times the largest column.
- **Default path unchanged**: without a limit, start, cold and warm are within run-to-run noise of
  lot 3 at 1 M and 10 M.
- Under a limit the start pays the streamed open of lot 2. At 300 MB and above the cold and warm
  times are those of an unlimited session. At 200 MB at 10 M the high-cardinality queries (Q06,
  Q07, Q17, Q18) read `ClientKey` again on each run (Q17 is the slowest warm); at 24 MB and below
  at 1 M every query reads its columns again: such limits trade time for memory, never answers.
- Under a tight limit the stored data decompresses through the lean reference decoder (about
  10 MB of buffers) instead of the parallel one (about 30 MB for one thread, 90 MB for 20).

### Extrapolation to 100 M rows (not regenerated for this work)

At 100 M rows (10 M customers; lot 3's estimates for the open and the columns):

- **Q17** (a `TOPN` by customer) needs, under a cap or a limit: the flat combinations (40 MB,
  against 400–560 MB of small vectors before), its grouped scan's state (24 bytes per customer,
  about 240 MB, 480 MB while its partitions are joined; the routed rows held to a window), the
  `TOPN`'s heap and blocks (a few MB), and `ClientKey`'s values and id table (about 270 MB,
  kept). About 0.8 GB in all, against more than 2 GB of formula-engine tables and routed rows
  without a cap.
- **Q18** counts the customers without building them (unchanged).
- **A limit of about 1.6 GB** (a budget of 0.8 GB for what is kept, the same for the query) should
  answer all 22 queries; below about 1.2 GB Q17 is refused cleanly, the other queries answering,
  more slowly as the limit shrinks (columns read again).
- The fixed base (measured at 10 M below) grows with the model's metadata, not with the rows.
- To be measured at the next milestone, once the 100 M data is regenerated.

### Left

- A grouped scan holds one state per group: a grouping whose states do not fit was refused.
  `TOPN` and cut `ORDER BY` now go by ranges of groups ("Groupings by ranges", below).
- A column's values (its dictionary) must fit (lot 3).
- Not counted (the base): see "Setting and semantics". The viewer's results cache (at most 20,000
  results) and BIcraft's own data snapshot are the largest of them on big models.
- Under Windows the process peak is measured from outside (`engine-bench`); in-process only on
  Linux (`VmHWM`).

## Groupings by ranges

### What changes

Under a query cap or a memory limit, a `TOPN` over a `SUMMARIZECOLUMNS` and an `ORDER BY` cut by
`max_rows` go block by block (lot 4). Their grouped scans were still computed whole: one state per
group (a sum: 24 bytes per customer, twice while the partitions are joined). So Q17 at 10 M
(1 M customers, about 47 MB of states) was refused below about 55 MiB of cap or a 170 MB limit.
Now, when that whole scan is refused:

- **The groups are cut into ranges** of consecutive group numbers (the number the whole scan gives
  a group from its codes, the first grouping column varying slowest). A range holds as many groups
  as fit in half of what the query may still use, beside the candidates the heap may keep, at every
  item's state plus one scan's (twice) per group.
- **One bounded grouped scan per range and item** (`bicraft_scan::scan_groups_range`,
  `scan_ordered_range`): the rows of other groups are skipped, and the sink holds the range's groups
  only. The workers' states are held to a quarter of the room. When per-worker sinks would not fit,
  the range's scan is radix-partitioned (one shared state per partition, rows routed by windows)
  rather than run on one thread.
- **Then every combination whose group falls in the range** is offered to the same bounded heap
  (`TopSel`), by its position among the combinations. A combination of codes no column holds (no
  group: every value blank) goes with the first range, as the whole path reads it.
- **A range whose scan or states are refused is halved**, down to one group. Only a range of one
  group that does not fit is refused, with the usual error naming the part and the cap or limit.
- Nothing changes when the states fit. The default unlimited path compiles to the same code: the
  range check is a generic folded away. Other consumers of a grouping, which need every group's
  value at once, are unchanged.

### Why the answers are the same

- **Each group's value is the whole scan's.**
  - A group's state only depends on its own rows.
  - The kernel is chosen from the whole grouping, not from the range, so a range never switches
    kernel (integer sums by data id or by code, histograms, ordered double sums). The histogram and
    bitmap size checks are made on the whole grouping, without allocating.
  - Integer sums, counts, ranks, bitmaps and histograms do not depend on the order of the rows.
  - Double sums go through the same morsels (64 Ki rows, whatever the threads or the range). Each
    morsel's sink holds the group's partial sum over the same rows, and the sinks are merged in row
    order: the same operations on the same values, so the same bits (unit test below).
- **Every group is in exactly one range**, and every combination is offered once.
- **The selection does not depend on the order of the offers.**
  - A row is dropped only when it comes after the heap's worst, which is never better than the
    final `take`-th.
  - Positions keep the combinations' order. The candidates are sorted by position before the final
    selection (every key, ties by position).
  - The number of kept groups is the sum over the ranges.

### Cost

One scan of the fact per range, plus one pass over the combinations per range. Under a budget where
the columns are read segment by segment, each range's scan reads every segment again. The ranges'
results are not kept between queries (they are partial): the warm run computes them again.

### Tests

- `crates/scan/src/tests.rs`, `grouped_scans_by_ranges_give_each_group_its_whole_state`:
  - sums, first rows, counts and double sums (compared bit for bit) of a two-column key with up to
    1.5 M groups;
  - plain and compressed columns, filtered or not, 1 and 4 threads;
  - ranges of 1 group to more than every group, a range past the end (empty);
  - workers' states held to one byte (radix) or unbounded;
  - each group equals the whole scan's.
- `crates/engine/src/preview_eval_mem_tests.rs`:
  - `topn_over_a_grouping_by_ranges_gives_the_same_rows`:
    - the 36 `TOPN` shapes of lot 4, plus distinct counts, medians (histograms), a two-column
      grouping across a relationship, a filter leaving most ranges empty, and `ORDER BY` cut at 1,
      10 and 2,999 rows;
    - dirty (blank customers) and clean data, compressed and plain columns;
    - forced ranges of 700 and 3,001 groups, ranges from the room under 96 K and 48 K caps, and
      ranges of one group on a 200-customer star;
    - every answer equals the uncapped one (under the caps: or is a clean refusal).
  - `a_grouping_whose_states_do_not_fit_is_answered_by_ranges`: 30,000 customers under caps of
    1 M down to 384 K are answered by ranges with the uncapped rows; under 2 K the query is refused
    cleanly, then the session answers.
- The bench differentials (below).

### Measured (2026-10-26, Windows, release, on AC, engine bench files)

**Same answers.** The 22 queries twice per session at 10 M, against a session without a budget or
limit (`bench_queries_under_budgets_equal_the_unlimited_answers`,
`bench_queries_under_limits_equal_the_unlimited_answers`):

| Budget / limit | Differences | Refused (of 44) | Lots 4 and 5 | 44 answers | Pool peak |
|---|---:|---:|---|---:|---:|
| 80 MiB budget | 0 | 0 | 0 refused | 1.04 s | |
| 50 MiB budget | 0 | 0 | 2 refused (Q17) | 4.15 s | |
| 30 MiB budget | 0 | 0 | 2 refused (Q17) | 6.41 s | |
| 200 MB limit | 0 | 0 | 0 refused | 0.97 s | 191 MB |
| 150 MB limit | 0 | 0 | 2 refused (Q17) | 1.13 s | 145 MB |
| 120 MB limit | 0 | 0 | | 1.53 s | 118 MB |

The pool's `refused` counter shows 2 at every limit: the whole scan's reservation, refused before
the ranges answer.

**Time and process peak** (`engine-bench bicraft`, one round, `BICRAFT_MEMORY_BUDGET` or
`BICRAFT_MEMORY_LIMIT` in the server's environment, aggregations off):

| Setting | Peak working set | Q17 cold / warm |
|---|---:|---|
| none | 491 MiB | 104 ms / 31 ms |
| 80 MiB | 192 MiB | 213 ms / 220 ms |
| 50 MiB | 193 MiB | 707 ms / 705 ms (was refused) |
| 30 MiB | 190 MiB | 995 ms / 1.01 s (was refused) |
| 200 MB | 210 MiB | 136 ms / 134 ms |
| 150 MB | 157 MiB | 259 ms / 235 ms (was refused) |
| 120 MB | 142 MiB | refused: `Ventes[Montant]` (25.4 MB) over the limit beside 97.9 MB reserved |

- Every answer is identical to Desktop's in every run. At 120 MB, 21 of 22 answer.
- **Default path**: unchanged at 1 M and 10 M. In an interleaved A/B against `main` (3 rounds,
  10 M), per query the cold runs overlap (Q17 98–104 ms on both), so the difference is noise.
- Below the working set (50 and 30 MiB), every query over `ClientKey` and the fact's big columns is
  much slower, as in lot 3: each range's scan reads the columns' segments again through the
  segment cache. Q17 now answers in 0.7–1.0 s instead of being refused.
- At 120 MB in the server process, Q17 is refused by lot 5's column admission, not by its grouping.
  `Montant` is read whole (it is under half the budget), and its 25.4 MB do not fit beside the
  97.9 MB already reserved. The in-process differential, with less reserved beside it, answers.
  Reading such a column segment by segment when its whole read is refused would lift this (left).

### Left

- Other consumers of a grouping whose states do not fit (a `SUMMARIZECOLUMNS` returned whole, an
  iterator over it) still compute it whole. Their answer holds every group anyway; ranges would only
  save the join's second copy.
- Items keyed differently (an item over another fact that not every grouping column reaches) do not
  share one group numbering. Such a `TOPN` is still refused when its states do not fit.
- A column refused whole under a limit now falls back to segments on demand ("Re-reads below the working set").

## Re-reads below the working set

Below a query's working set, lots 3 and 5 stayed correct but were much slower, because columns
were read again from the spill file on every query. At 10 M rows under 30–50 MiB, queries took
about 130 ms; under a 200 MB limit, Q17 read `ClientKey` again on
every warm run. The traces (`bench_queries_under_budgets_equal_the_unlimited_answers` with
`BICRAFT_BUDGET_TRACE=1`: per run, its time, columns read, evictions, segment loads and hits) show
four causes:

- **Segments read once per morsel.** A scan over several columns read segment by segment holds
  about two segments of each column at a time. With more columns than the cache held, a segment was
  evicted while the other workers still needed it, then read again for the next morsel: 100 to 200
  segment loads per query, for 10 segments per column.
- **Least recently used flooding, at both levels.** A scan repeated over more segments than the
  cache holds evicts each segment just before the next pass needs it, so it gets no hits. The same
  happens with columns: a query run again, whose columns do not all fit, evicted mid-query the very
  columns it read next, and so read all of them again on every run.
- **Storage caches dropped first.** Their few kilobytes went at every enforcement, so a warm run
  could not be answered from them and read its columns again.
- **Segments ahead of columns.** The segment cache kept up to half the budget ahead of the
  decoded columns. Evicting a column means reading it again whole, which costs far more than
  reading one segment again.

### What changes

**The segment cache** (`crates/scan/src/lazy.rs`) works as in 2Q / segmented LRU:

- *protected* part:
  - at most three quarters of the cache;
  - a segment enters it when it is used again while kept, or read again soon after it was evicted
    (a short history of evicted segments);
  - a protected segment leaves only when it is stale (unused for two passes over every column
    reading through the cache) or when the bound shrinks.
- *probation* part: every other segment, least recently used out first.
- The eviction order is: probation before protected, segments no scan holds before held ones,
  stale before fresh.
  - So a new segment never displaces a protected segment that is still in use.
  - A repeated scan over more segments than fit finds the protected share on every pass (at least
    three quarters of the cache); the rest streams through probation.
  - A one-time scan of another column flushes nothing.
  - When the working set changes, the stale entries give way.
- **One read per segment.** A segment being read is read once: the other threads that need it
  wait for that read (`OnceLock`). A segment evicted while a scan still holds it is handed out
  again rather than read again (a weak reference per recent segment).
- **Each thread remembers its last four segments** instead of one: a scan over several columns
  alternates between them.
- **The column's first pass is reused.** The first pass of a column read segment by segment
  (statistics, first-seen ids) offers its segments to the cache. They are kept while they fit
  without evicting anything, so the scan that follows starts with them.
- `dax.memory`'s `segment_cache` adds `protected_bytes` and `shared` (segments handed out without
  a read).

**Columns** (`crates/engine/src/preview_memory.rs`, `Memory::eviction_order`). The order in which
columns are evicted, first to last:

1. columns the running (or last) evaluation did not use;
2. fewest evaluations using them (each evaluation counts once; halved every 64 evaluations, and
   kept when a column is evicted, so a column read again keeps its history);
3. among equal counts, most recently used first.

This order fixes three cases:

- A query run again finds the columns it read last time.
- A query whose columns do not all fit reads again only the column it reads last, instead of all
  of them. Within one evaluation, most recently used first is the optimal order for a loop.
- A one-off query does not push out the usual working set.

`dax.memory` adds `column_reads` (stored columns read under the budget, re-reads included).

**Storage caches.** A storage cache under an eighth of the budget is now dropped last, after the
columns not in use; a larger one is still dropped first (since 2026-12-23, only its largest results).

**Segments and columns** (`State::enforce_core`, `memory::segment_floor`). The segment cache is
set apart up to an eighth of the budget. Above that, up to half the budget, it keeps what the
columns leave and is shrunk when the columns need the room.

**A column refused whole under the limit is read segment by segment** (`Ctx::column`). The case:
at a 120 MB limit, `Ventes[Montant]` (25 MB of files) could not be admitted beside 98 MB already
reserved, so Q17 was refused. Now, when the reservation of a whole read (its files) is refused,
or the reservation of its decoded size is refused:

- the column is read segment by segment instead, admitted for its dictionary file and then for
  its values and id table;
- the first pass reads its batches in what the limit leaves (at least one segment);
- it is refused only when even that does not fit, or when a segment is over what the budget leaves
  for one segment.

**Unchanged:**

- Without a budget or a limit, nothing here runs. A column's use is counted only under a budget.
- Every reservation and bound is the same as before: the cache's bytes stay within its cap and its
  reservation, columns within the budget, and the pool within the limit.
- Answers never change. A column read again is a new identity, so the cache cannot serve a segment
  of an earlier read. A dropped column removes its segments, its history and its pending reads.

### Tests

`crates/scan/src/lazy.rs`:
- `a_repeated_scan_larger_than_the_cache_finds_its_protected_share`: 20 segments, a cache of 8.
  The first pass reads 20 segments; from the third pass on, at most 15 (plain LRU: 20). The cache
  stays bounded, and the protected part stays within it.
- `a_single_scan_of_another_column_does_not_flush_the_protected_segments`.
- `stale_protected_segments_give_way_to_a_new_working_set`.
- `threads_reading_the_same_segments_read_each_once`: 8 threads over 20 segments, 20 reads.
- `a_shrunk_cache_keeps_to_its_bound_and_a_dropped_column_leaves_nothing`.
- `segments_offered_by_the_first_pass_are_kept_while_they_fit`: nothing is evicted, and the next
  pass finds them.
- The lot 3 tests (same codes and scans, bound, a dropped column's segments forgotten, a column
  read again reads its segments again, failed reads) are unchanged.

`crates/engine/src/memory_budget_tests.rs`:
- `a_query_repeated_over_more_columns_than_fit_reads_again_only_one`:
  - three columns under a budget that holds two and a half, five runs;
  - the first run reads 3 columns, later runs at most 1 (least recently used first: 3 every run);
  - same answers, kept columns within the budget, and a small storage cache kept.
- `a_one_off_query_does_not_evict_the_usual_columns`.

`crates/engine/src/memory_limit_tests.rs`:
- `a_column_refused_whole_under_the_limit_is_read_segment_by_segment`:
  - a pool whose free room is under the column's files and decoded size;
  - the query answers, with the column read segment by segment, nothing refused, the peak within
    the limit;
  - with 16 bytes left, a clean refusal, then the same answer once the memory is back.
- The bench differentials take `BICRAFT_BUDGET_REPEAT=k` (each query `k` times in a row, as
  the bench's warm runs).

### Measured (2026-10-26, Windows, release, engine bench files)

**Same answers.** The 22 queries, each run 3 times in a row, two rounds per session, against a
session without a budget or limit: **0 differences**.

| Rows | Budget / limit | Before (lot 5) | Now | Columns read | Segment loads |
|---|---|---:|---:|---:|---:|
| 10 M | 80 MiB | 2.24 s | 2.04 s | 84 → 85 | |
| 10 M | 50 MiB | 5.20 s | 0.84 s | 218 → 64 | 5,337 → 88 |
| 10 M | 30 MiB | 8.69 s | 1.83 s | 250 → 80 | 10,102 → 447 |
| 1 M | 16 / 8 MiB | | 0.49 / 1.25 s | 83 / 222 | 0 / 28 |
| 10 M | 200 / 150 / 120 MB limit | | 1.68 / 2.62 / 2.60 s | | |

- **Before.** The "Before" column is lot 5's code, with aggregations on. With aggregations on, a first
  version of this change took 0.95 s and 2.47 s at 50 and 30 MiB; the "Now" column is with aggregations off,
  as the engine bench runs.
- **Errors.** The 6 errors at 50 and 30 MiB are lot 4's query cap: Q17's grouped scan (46.8 MB)
  over a 50 or 30 MiB cap, as before.
- **Limits.** The pool's peak stays within every limit (197.7, 146.3 and 119.7 MB) and nothing
  stays reserved. At 120 MB Q17 now answers: 6 whole reads refused by the limit, each read
  segment by segment instead.

**Engine bench** (`engine-bench bicraft`, one round; 22/22 identical to Desktop in every run;
peak working set of the warm session; the 50 and 30 MiB runs with `BICRAFT_QUERY_BUDGET=0`, as
lot 3 measured them before the query cap):

| Rows | Budget / limit | Peak |
|---|---|---:|
| 10 M | none | 490 MiB |
| 10 M | 80 MiB | 193 MiB |
| 10 M | 50 MiB | 229 MiB |
| 10 M | 30 MiB | 217 MiB |
| 10 M | 200 MB limit | 208 MiB |
| 10 M | 150 MB limit | 160 MiB |
| 10 M | 120 MB limit | 142 MiB (Q17 refused before, answered now) |
| 1 M | none | 71 MiB |
| 1 M | 16 MiB | 41 MiB |
| 1 M | 8 MiB | 42 MiB |

- **Default path.** Without a budget nothing changes: the default runs are within run-to-run
  noise at 1 M and 10 M.
- **Tight budgets.** Under 50 and 30 MiB at 10 M, the warm runs are answered from the kept storage
  cache and columns, so the warm worst case no longer reads its columns again. Cold runs (a fresh
  session per query) still read their columns segment by segment once; the scan finds the first
  pass's segments.
- **Under a 200 MB limit** Q17 keeps `ClientKey` between runs.
- **Still slow:**
  - Q17 warm at 1 M under 16 and 8 MiB (35 and 50 ms). Its working set (`ClientKey` and
    `Montant`) is over the budget, so one column is read again on each run.
  - At 1 M under 8 MiB, the cold runs (a fresh session reads `Montant` segment by segment:
    21–28 ms).
  - At 10 M under 30 MiB, Q19 and Q04 cold (44 and 21 ms).

### Left

- A whole column read again (`ClientKey` at 10 M, 50 ms) costs the same as its first read. Keeping
  the dictionary (or the first pass's first-seen ids) when the column is evicted would make the
  re-read cheaper, at the cost of counting that kept memory.
- A query whose working set is over the budget still reads one column again on each run.
- Cold runs under budgets below a column (1 M at 8 MiB) pay the first pass segment by segment.

## Values read when a query needs them

2026-12-23, on Linux, with a model of 30 M rows whose sales belong to 3 M customers and 10 M orders
(`cargo xtask engine-bench gen --variant skew`). Lots 1 to 5 had been measured on dictionaries of 1 M
numbers at most. Here a column's *values* are the largest thing in memory, and three defects showed:

- **Dictionaries kept whole.** A column brought its whole dictionary, each value a `CellValue` and each
  text an allocation of its own: 640 MB for the 10 M order numbers whose file takes 130 MB, to count
  them. Decoded, then found over the budget, the column was dropped and read again segment by segment,
  its dictionary with it.
- **What was not counted.** The row-by-row evaluator, which answers what the storage engine refuses,
  counted its groups only: not a group number per row, an index of the dimension's keys, every value
  written out, or the codes met by a distinct count. A save or a refresh decompressed the `DataModel` before
  asking whether it fits. Under a limit of 1 GiB in a container of 1,200 MiB, the system killed the process on the
  first page, and again on a refresh or a save.
- **Columns read again for one bit.** Whether a dimension has a blank row, whether a relationship
  matches, or a total already computed was forgotten with the columns: each visual read the fact's keys
  again (115 MB) to tell.

### What changes

**Values as the file stores them** (`Values`, `crates/engine/src/preview_store_values.rs`;
`StoredDictionary` and `IdDecoder`, `crates/vertipaq/src/stored.rs`).

- A column of the backup with at least 262,144 values keeps the data id of each code (nothing when they
  follow one another) and, when a query first needs a value, the `.dictionary` file as it is stored:
  13 bytes per order number instead of 64. A value is decoded from it where it is read.
- Counting, grouping, joining, summing a value-encoded column and telling blanks apart read no value:
  the dictionary is not even opened. A value-encoded column computes its values from the ids.
- The dictionary's bytes are reserved before it is read. One that does not fit is refused, naming
  the limit; one that cannot be read is an error. Either way what the evaluation made is dropped (it may
  come from blanks in place of values), the column goes, and the next query reads it again.
- A dictionary whose texts do not follow one another in the order of their handles is decoded whole, as
  before.
- What reads every number of a large column (a row expression, a sum of doubles) reads them on every thread
  (`Values::each`): on one, decoding them took as long as the scan (2026-12-24).
- Texts decoded over and over, twice as many as the column has, are written out and kept
  (`Values::keep_read_again`, 2026-12-24) where they take at most a quarter of the budget, if there is one: a
  search among a million names took half as much again at each query. A budget takes them back first, like
  the other values read, and they then stay in the file until they were read as many times again. Their size is added up
  once: the budget asks for it at every request, and 10 M texts took 95 ms to add up, on every answer.

**Sort keys in the memory of those before** (`Spare`, `crates/engine/src/preview_sort.rs`; `Values::with`). The
order of 3 M names is made again at each click when the budget cannot keep it: three passes, each decoding the
name and making its key, an allocation each. musl's allocator has one lock for every thread, and four threads
spent most of the click waiting for it. A pass now writes a name and its key over the last ones it
no longer needs.

**What goes, and in which order.** Before whole columns, a budget takes back the values read from the
dictionaries and the numbers per code made of them (`values_dropped` in `dax.memory`). This step
and the unpacked codes' one never ran once a read-only evaluation could start from the session's
columns (`preview_fork.rs`), whose weak references `Arc::get_mut` refuses: they run now. The storage
cache loses its largest results instead of all of them.

**What outlives a column.** A relationship's code map, and whether some row of the many side has no match,
are known by what the backup says of the two columns, not by where the columns are in memory: they serve
after both were evicted, without reading either. The maps are counted, at most an eighth of the budget.

**Row by row, but counted.** `Eval` reserves what it takes per row and per value before it takes it
(class `query`), matches keys through the session's code maps instead of an index of its own, and
reads numbers only for what it sums. Over the limit the visual is refused with the size, the table and the
limit. Two visuals no longer reach it:

- one of more than 20,000 combinations whose values do not depend on the order of the rows (counts,
  distinct counts, `MIN`, `MAX`, sums of Currency or whole numbers) is computed by one grouped scan per value
  (`exact_values`), the row-by-row evaluator coming second;
- a distinct count under several filters whose scan would sort a pair per row (16 bytes each) applies
  filters first when the pairs would take more than half of what the query may use (`pairs_fit`).

**Saves and refreshes** (`WriteMemory`, `crates/engine/src/write_memory.rs`) reserve each step before it: the
part, its backup (its size read from the framing, nothing decompressed), the rows of each table, the columns
being encoded, the new backup. Over the limit nothing is written and the message says what did not fit.
The rows are let go once encoded, and the new backup is written over the old one.

### Why the answers are the same

- A value read from its file is what the decoded dictionary gave: `values_read_one_at_a_time_are_those_decoded_whole`
  compares them bit for bit over random dictionaries of every kind, and damaged ones give the same value
  or an error.
- Codes do not change: they are numbered in the order the rows meet them, before any value is read.
- The order of evaluators changes only for values that no order of rows can change.
- The answers of the page below were compared with the version before, at each step: the same.

### Tests

`crates/engine/src/memory_values_tests.rs`, on 6,000 orders of 5,400 numbers (a column keeps its values in
its file from 16 on in tests); each was seen failing with its change turned off:

- `counting_and_grouping_read_no_value_and_others_read_them_where_they_are`: no dictionary read by the
  first, none written out by a filter, a search, `MIN`, `MAX` and `TOPN`, answers worked out by hand;
- `a_budget_smaller_than_the_values_counts_and_groups_them`: a quarter of what the values take;
- `a_damaged_dictionary_fails_the_queries_that_need_it_until_it_is_read_again`, and
  `a_dictionary_over_the_memory_limit_is_refused_and_the_session_goes_on`: nothing of the refused query stays;
- `a_dictionary_out_of_order_is_read_whole`: the first text of the second page moved before the others;
- `relationship_maps_outlive_their_columns` and `a_dimension_is_listed_without_the_facts_key_read_again`;
- `a_distinct_count_whose_pairs_do_not_fit_filters_first`;
- `the_row_by_row_evaluator_keeps_to_the_memory_limit`: refused with the limit named, then the storage
  engine's answer, no value read to count;
- `a_large_grouping_leaves_the_small_results_kept`;
- `a_text_read_over_the_last_one_is_the_columns`: also when reading one value reads another.

`a_query_repeated_over_more_columns_than_fit_reads_again_only_one` (above) guards the order in which things go:
without the values' step it reads two columns at each run. The first test of lots 1 and 5 has a tighter
budget than before, since values and unpacked codes now make room where whole columns had to go.

`crates/engine/src/preview_sort_tests.rs` has `a_sort_makes_its_keys_in_the_memory_of_those_before`: the order of
the stable sort, and fewer new keys than rows, where each pass made one a row.
`crates/vertipaq/src/stored.rs` has the three on dictionaries, and `crates/engine/src/refresh_pbix_tests.rs`:

- `a_refresh_and_a_save_are_whole_or_refused_under_any_limit`: fourteen limits, each half as large again as
  the one before;
- `a_backup_over_the_limit_is_refused_before_it_is_decompressed`: a part that could not be decompressed
  is refused by its size.

### Measured

2026-12-23, Linux, 4 cores, 16 GB, release build without link-time optimization, nothing else running. A model of
30 M sales, 3 M customers, 10 M order numbers, 100,000 products (`engine-bench gen --variant skew`, built by
`bicraft-cli run`): a PBIX of 448 MiB, a backup of 766 MiB, 1.4 GB once its columns are decoded. A page of ten
visuals (a table of the 3 M customers by name among them, two distinct counts) and four slicers, opened in
the HTML viewer (`bicraft-cli mcp --view`), then nine clicks, one slicer after the other, then cleared one
after the other. Aggregations off. Medians of three sessions; the peak is the largest of the three (`VmHWM`):

| Limit | | Open, first page | A click, median | Worst click | All | Peak | Visuals refused |
|---|---|---:|---:|---:|---:|---:|---:|
| none | before | 21.0 s | 6.6 s | 11.5 s | 81 s | 3,386 MiB | 0 |
| none | now | 3.5 s | 2.1 s | 5.8 s | 24 s | 2,549 MiB | 0 |
| 1 GiB | before | 5.1 s | 12.1 s | 18.7 s | 115 s | 2,438 MiB | 0 |
| 1 GiB | now | 2.8 s | 2.0 s | 2.3 s | 19 s | 1,004 MiB | 0 |
| 512 MiB | before | 23.5 s | 19.3 s | 23.5 s | 177 s | 2,186 MiB | 13 |
| 512 MiB | now | 3.2 s | 6.8 s | 7.4 s | 57 s | 804 MiB | 0 |

The same page with the static musl build, the container image's, in a container of 1,200 MiB under 1 GiB and of
700 MiB under 512 MiB (medians of three sessions too; nothing refused, nothing killed):

| Limit | Sort keys | Open, first page | A click, median | All | Peak |
|---|---|---:|---:|---:|---:|
| 1 GiB | allocated one by one | 3.3 s | 13.8 s | 116 s | 740 MiB |
| 1 GiB | in the memory of those before | 3.0 s | 4.1 s | 37 s | 736 MiB |
| 512 MiB | allocated one by one | 3.9 s | 17.9 s | 141 s | 643 MiB |
| 512 MiB | in the memory of those before | 3.5 s | 9.2 s | 80 s | 643 MiB |

- **In a container of 1,200 MiB** with `BICRAFT_MEMORY_LIMIT=1G`, the version before was killed by the system on
  the first page. Now the page, the clicks, then a refresh and a save (both refused, below) go through, the process at
  995 MiB at most on the page.
- **The answers.** Of the 100 answers of a session (ten visuals, ten states), all are the ones the version before
  gives without a limit, but at 512 MiB four that hold the same first 1,000 rows of the table of customers
  and say "more than 1,000 rows" where the others count them: its first rows are found without a row per customer.
- **The 14 queries of the skewed bench** in one session (each once, then three times): 14.1 → 12.5 s and
  2,643 → 1,999 MiB without a limit, 60.6 → 28.8 s and 2,393 → 1,397 MiB under 1 GiB (one run each). S10, a `TOPN`
  of the 3 M customers with a distinct count of orders each, is refused under 1 GiB as before: its 458 MiB of
  pairs are over the query's cap. The other answers are the same.
- **What it costs.** A filter, a search or an order over a column of millions of texts decodes them at each
  evaluation, without a limit too: over the 3 M names, `=` 190 → 300 ms, `CONTAINSSTRING` 1.3 → 1.6 s, the first five in
  order 0.5 → 0.7 s (medians of five).
- **The allocator.** glibc keeps freed memory; with `MALLOC_ARENA_MAX=2`, `MALLOC_TRIM_THRESHOLD_=1048576` and
  `MALLOC_MMAP_THRESHOLD_=1048576` in the environment the page peaks at 549 MiB under 512 MiB and at 789 MiB
  under 1 GiB, in the same time. The 14 queries above, in one session under 1 GiB in a container of
  1,200 MiB: the system still kills the process, four sessions out of five, at S04 or at S07 (the 501
  largest of 10 M order numbers). The static musl build answers them there in five sessions of five, at
  1,068 MiB at most ([G439](gaps-done.md#g439-memory-a-limit-does-not-count-2026-12-23-closed-2027-01-01)).
- **A refresh and a save.** 3 M rows (a part of 53 MiB): a refresh peaks at 970 MiB instead of 1,094, a save after
  adding a measure at 309 MiB instead of 398. Under a limit of 600 MiB the refresh is refused before it writes
  anything (it reached 1,155 MiB before). At 30 M rows under 1 GiB both are refused in half a second, where the
  process was killed: the backup alone does not fit beside the part.
- **100 M rows** (the standard bench): its 22 queries, twice each, stay within a container of 2,300 MiB under
  `BICRAFT_MEMORY_LIMIT=2G` (peak 1,830 MiB, nothing refused). Under 1 GiB in 1,200 MiB, Q17 takes the glibc
  build past the container (G439); the musl build answers the 22, twice each, at 1,042 MiB at most, the
  same answers.

### Left

- A refresh and an import hold the rows of one table at a time since 2026-12-24, and no longer the encoded files nor the new part since
  2026-12-28: large ones wait in a temporary file
  ([pbix-package.md](../formats/pbix-package.md#writes-that-do-not-hold-the-backup-bicraft_pbixmetadata_save-g438-2026-12-24)). The rows of the largest
  table are still held whole ([G438](../gaps-open.md#g438-a-save-and-a-refresh-hold-the-whole-datamodel-2026-12-23)).
- What the allocator keeps, on Linux since 2026-12-24 with another allocator
  ([below](#what-the-allocator-keeps)).
- The ranks of a text column (sorting 3 M customers by name) read its whole dictionary and take 8 bytes per
  value; a column refused at that point is refused, not sorted in pieces.
- At 512 MiB each visual of the page still reads the fact's keys again (115 MB, half of the budget): columns
  shared by the visuals of a page could be read once for all of them, in an order chosen for that.

## Memory while questions are answered

2026-12-24, [G750](gaps-done.md#g750-memory-held-while-questions-are-answered-2026-12-24-closed-2027-01-01). Each block allocated while
the 26 questions of a model of `engine-bench unseen` are answered was counted under the code that asked for it, on five
models of 10 M rows. What held most, and what holds it now:

| What | On | Before | Now |
|---|---|---|---|
| The index of a text column's values, made to look up one or two of them (`CodeIndex`, `preview_store_index.rs`) | 10 M names | a map with a copy of each key, 2.2 GB, 14 s to make | a table of codes with some bits of each key's hash, 64 MB; the value a code gives is compared |
| The codes a relationship matches (`rel_map_of`) | keys of 10 M members | the same map while it was made, 1.8 GB | the same table, on every thread |
| A long range of a compressed backup (`dec_ranges.rs`) | a dictionary of 220 MB | decoded whole beside it, its matches too: 560 MB more | 16 MiB at a time, 8 MiB kept from one piece to the next |
| Blocks kept for the next read of the backup | every model | 32 MiB and their matches, as long as the file is open | let go of when the query ends |
| Totals by group that a word does not hold (`sums.rs`) | 7 M groups | 24 bytes a group | 12 when 64 bits hold any group's sum |
| Sums of doubles by many groups (`ordered.rs`) | 5 M groups | 44 bytes a group for all of them at once, then the totals; the rows in lists that double as they grow | the rows routed all at once when they take less, in one list a block of rows as long as it needs, and the states of a few ranges at a time |
| Numbering the combinations rows hold (`combined.rs`) | 10 M rows | lists that double as they grow, 611 a block of rows, and each row's place | two lists a block of rows, as long as they need |
| Texts decoded again and again, then written out (`Texts`, `preview_store_values.rs`) | 10 M descriptions | each in a cell and an allocation of its own, beside their dictionary: 1.2 GB | one after the other, 4 bytes each to say where they end, in place of the dictionary |
| A list of combinations and the one kept (`ListCodes`) | 8 M combinations | two copies | the same codes |
| A column of a dimension on its way to the facts (`build_lut`) | 10 M members | unpacked, and kept so | read where it is |
| Numbering a column's ids far apart (`first_seen_ids`) | 1 M ids among 390 M | a set of bits for each thread, 49 MB each | the ids hashed, 8 MB each |
| The code of an id far apart (`idtable.rs`) | the same | 98 MB | some 20 MB |
| One more entry (the blank row) at the end of a list of rows | 10 M rows | the list doubled | room made for it |

### What the allocator keeps

glibc's allocator keeps what is freed: once the questions were answered the process held 1.3 to 2.6 times what was allocated. On
Linux `bicraft-cli` and the desktop app now allocate with mimalloc (MIT, `licenses/mimalloc`), which gives
freed memory back about a second later when it is asked for more, and at once from 32 MiB on; an evaluation of a quarter of a
second or more ends by giving back all of it (`bicraft_mem::give_back`), which a shorter one would pay for in time. Giving
everything back at once whatever its size (`MIMALLOC_PURGE_DELAY=0`) took a further fifth off the highest
peaks and made queries that ask for much memory 15 to 40 % longer: the system clears each page again. It is not done.
Windows and macOS keep their own allocators, which nothing asks to give back: what stays of the questions that ended takes no room
  of the limit when the next one begins (`begin_from_what_stays`, `crates/mem`; on a Mac, everything after a large question was refused, 2026-12-29). Not measured.

**A server (2026-12-28, G961).** The allocator keeps what is freed by thread, and each team of workers kept its own as long as it was parked. `bicraft_mem::give_back_everywhere` now asks
them all, a team at work once its loop has ended: at the end of an evaluation of a quarter of a second or more, of any while the process holds as much as its limit, and before a
question is refused. `bicraft-cli serve` also has the allocator give memory back a second after it is freed, not four, and by pages of 4 KiB, not of 2 MiB (`keep_little`, `apps/bicraft-cli/src/main.rs`).

### What a server holds beyond its limit

`bicraft-cli serve` with the plan by blocks (`BICRAFT_BATCH=1`), two drawn models of 10 M rows (`claims`, `events`, seed 735291, packages of 309 and 447 MB), thirty questions each, 14 s a run, 4 cores, Linux
(2026-12-28, G961; `oracles/open-bench/askers.py`). The highest resident memory of the process in MiB, and the questions refused, before and after; two runs of the same differ by up to a third.

| Limit | Askers | `claims` before | after | `events` before | after |
|---|---:|---|---|---|---|
| 768 MiB | 4 | 1,210, 46 refused | 958 to 1,072 (two runs), 2 in all | 1,209, 24 refused | 1,024 to 1,402 (six runs), 2 in all |
| 1,536 MiB | 4 | 2,090, 18 | 1,504 and 1,639, none | 1,848, 17 | 1,642 and 1,743, none |
| 1,536 MiB | 16 | 2,195, 19 | 1,435, none | 2,018, 16 | 1,550, none |
| 4 GiB | 4 | 3,490, none | 2,942, none | 4,040, 4 | 3,282, none |
| 4 GiB | 16 | 3,721, 1 | 3,913, none | 3,804, 4 | 3,236, 1 (its time was over) |

- **What passes it** is what reading a column of ten million different values takes for a moment: it depends on the model, not on the limit. Without room for it, one thread at a time goes on (`bicraft_mem::passing`).
- **The margin** is therefore half of the limit and 256 MiB: 1,408 MiB for 768, the closest of the runs above. A server that sizes itself takes two thirds of its container but for 256 MiB, which is the same the other way round. A model with larger columns under a limit so small may still pass it.
- **Answers a second** under 1,536 MiB, four askers, the questions that nobody was refused (three pairs of runs by turns, medians): 41.1 before and 40.6 after, 57.7 and 56.5.

### What the limit counts

`cargo run --release -p bicraft-engine --example memory_count -- FILE QUERIES.json`, with `BICRAFT_MEMORY_LIMIT` set, writes
for each query what is really allocated beside what is reserved, at its highest and once it has answered.

- **Kept once a query has answered**: on the 78 questions of the three models of seed 884482, what is reserved and what is allocated agree within a tenth, or 16 MB, on all 78 (the farthest 4.1 % apart).
- **While a query runs**: what the queries before it had added to the columns (an index, numbers, texts) left the
  count as soon as the next one began, up to 270 MB on `members`; it stays now (`Memory::column_bytes`). The keys of a
  relationship, the rows of a relationship on the way to the facts and the combinations of a row expression are
  reserved, which were not. At the highest moment of each question they agree within a tenth, or 16 MB, on 68 of the 78.
  Six reserve less than they take and four more ([G750](gaps-done.md#g750-memory-held-while-questions-are-answered-2026-12-24-closed-2027-01-01)).

### Tests

- `preview_store_index.rs`, `a_value_is_found_at_the_first_code_of_its_key`: keys met twice, texts in another case, numbers.
- `preview_store.rs`, `distinct_ids_are_those_the_rows_meet`: also with the ids hashed, and in bits, whatever they are.
- `memory_values_tests.rs`: `what_queries_added_to_the_columns_stays_counted_during_the_next_one`,
  `texts_written_out_take_the_place_of_their_dictionary`.
- `preview_eval_held.rs`, `a_list_and_the_one_kept_share_their_codes`.
- `dec_ranges.rs`, `a_long_range_is_not_held_beside_its_bytes`; random ranges are also read by pieces of 70,001 and 300,000 bytes.
- `bicraft-scan`: `totals_near_64_bits_are_exact`, `ids_that_share_their_entries_have_their_codes`,
  `rows_and_the_blank_one_after_them_take_no_more_than_that`, and the ordered sums by windows of one and two morsels.

### Left

[G750](gaps-done.md#g750-memory-held-while-questions-are-answered-2026-12-24-closed-2027-01-01).

## Gestures under a limit (2026-12-29)

What each gesture costs under a limit of 4, 2, 1 and a half times what its questions hold (what is kept between two and what one takes), beside the
same without a limit, before and after the corrections of [G1040](gaps-done.md#g1040-the-engine-on-by-default-run-where-no-suite-had-run-it-what-is-left-2026-12-29-closed-2027-01-02).
`oracles/open-bench/limits.py` (kept by the maintainers), Linux, 4 cores, release without link-time optimisation, one run each on an idle machine, `bicraft-cli mcp`, BIcraft alone.

**A page of 12 visuals** over 400,000 synthetic rows, whose questions hold 72 MB. Seconds, before → after; "let go" is the columns, values and results let go of, then the columns read:

| Gesture | No limit | 4 times (287 MB) | 2 times (143 MB) | 1 time (72 MB) | Half (36 MB) |
|---|---:|---:|---:|---:|---:|
| The page, first time | 0.18 → 0.17 | 0.17 → 0.17 | 0.18 → 0.18 | 0.49 → 0.49 ¹ | 0.30 → 0.28 ¹ |
| Again, results cleared | 0.08 → 0.08 | 0.07 → 0.07 | 0.07 → 0.07 | 0.17 → 0.16 ¹ | 0.22 → 0.21 ¹ |
| Export to PDF | 0.23 → 0.22 | 0.22 → 0.22 | 0.22 → 0.24 | 0.42 → 0.41 | 0.52 → 0.53 |
| Save | 0.06 → 0.06 | 0.06 → 0.06 | 0.06 → 0.06 | 0.06 → 0.07 | 0.06 → 0.06 |
| Refresh | 0.24 → 0.24 | 0.24 → 0.25 | 0.24 → 0.24 | refused | refused |
| Let go, read (page; again; PDF) | none; 13 columns read once | the same | the same | the same | 12, 13; 13, 5; 12, 4 |
| Most the process held, all gestures | 247 → 255 MB | 237 → 239 | 250 → 260 | 221 → 230 | 218 → 218 |

¹ One visual, a list of some 180,000 texts, is refused, before as after; the time over the first columns is what it is tried for. No other answer differs, at any limit.

**The two pages of the Retail template**, whose questions hold 1.4 MB: 0.04 s without a limit, 0.06 s under 5.8 MB, the PDF 0.16 s at both, before as after. Under 2.9 MB and less its tables cannot be read at all, and every visual says so.

**Measures that each read the one or two before them**, asked for one value. The least limit is 1 MB for a thousand; for four thousand, 1 MB before and 16 MB after. Seconds and the most the process held:

| Measures | No limit | Limit of 64 GB, before | after | Small limit, before | after |
|---|---:|---:|---:|---:|---:|
| 1,000, through variables | 0.04 s, 83 MB | 0.07 s, 166 MB | 0.04 s, 82 MB | 0.09 s, 160 MB | 0.06 s, 83 MB |
| 1,000, through `CALCULATE` | 0.04 s, 86 MB | 0.06 s, 130 MB | 0.04 s, 86 MB | 0.06 s, 135 MB | 0.04 s, 86 MB |
| 1,000, through `SUMX` | 0.09 s, 104 MB | 0.19 s, 248 MB | 0.09 s, 103 MB | 0.18 s, 253 MB | 0.09 s, 104 MB |
| 4,000, through variables | 0.15 s, 146 MB | 0.83 s, 1,652 MB | 0.22 s, 145 MB | over 30 s, 1,523 MB | 0.16 s, 146 MB |
| 4,000, two each, under 16 MB | 0.13 s, 145 MB | | 0.13 s, 145 MB | over 10 s | refused in 0.09 s |

The last line is refused because the stack takes more than the 8 MB a question may have there; it was going on when it was stopped, and nothing said why.

**On the code of 0.16.1** (2026-12-30, by the same script, `day-0162` and this branch on one machine): twice as much of the stack is left between two looks ([G1194](../gaps-open.md#g1194-questions-that-could-end-the-program-by-their-stack-2026-12-30)), so deep measures want more of it.
A part is of 16, 8, 4 or 2 MB, the largest that leaves a quarter of itself free. Measures through variables: 1,000 under 16 and 8 MB, refused after 2 s → 0.07 and 0.04 s; 4,000 under 128 MB, 0.8 s and 1,631 MB → 0.12 s and 126 MB; 4,000 under 64 MB, refused after 30 s and 1,199 MB → refused in 0.08 s and 93 MB.

**What was behind it**: a copy of all that was held before each expression, and a stack asked for by 16 MB alone. The pages lose little to a limit: what they let go of is read again from the file in
milliseconds, and no sort or walk of what is kept weighed on them. What is left: [G1098](gaps-done.md#g1098-a-server-with-little-memory-what-is-left-2026-12-29-closed-2027-01-01).

## Memory told and held (2026-12-31)

Lot `memory-told-and-held` ([G1089](../history/gaps-done.md#g1089-a-question-holds-more-memory-than-it-reserves-on-a-program-without-a-servers-watch-2026-12-29-closed-2026-12-31), [G1068](gaps-done.md#g1068-the-new-engine-on-a-small-computer-2026-12-29-closed-2027-01-01), [G439](gaps-done.md#g439-memory-a-limit-does-not-count-2026-12-23-closed-2027-01-01), [G1136](gaps-done.md#g1136-what-a-file-or-a-user-makes-deep-on-the-stack-that-windows-gives-2026-12-29-closed-2027-01-01)).
Questions, a save, a calculated column and a calculated table saved, and a refresh, in an order drawn, under limits drawn between 64 MB and 1 GB, on three synthetic models that have little in common: `sales` (a star, a text of many buyers), `journal` (long texts and doubles, nearly all different),
`sensors` (twice as many rows, of few values). Each ends with the answer of a session without a limit, read again from the saved file by another process, or with a refusal that names the memory and what to do. The peak is the process' own (`VmHWM`), read from outside, each process in a cgroup of the margin of a pod (the limit, half of it and 256 MiB).
`oracles/open-bench/memory_told.py` (kept by the maintainers), Linux, 4 cores, test build, `bicraft-cli mcp`.

**216 gestures** (600,000 rows, 24 limits from 66 to 1,013 MB, seed 31), the same for the program before and after:

| | Before | After |
|---|---:|---:|
| The right answer | 185 | 186 |
| Refused in words that say what to do | 31 | 30 |
| Another answer, or a refusal that does not say | 0 | 0 |
| The program ended | 0 | 0 |
| Held more than the margin of a pod | 2 | 0 |
| The most held by the join of `sales` with itself, under 92 MB | 404 MB, refused after 49 s | 170 MB, refused after 2 s |

**With 1,500,000 rows** (`sales`, limits of 83 to 527 MB, seed 1) the program before was ended by the system twice in 45 gestures, both times on the join with itself, under 83 and 92 MB; after, 32 are answered, 13 refused, none ends, and that join is refused in 2 to 3 s with 197 and 214 MB held at most.

**A session that had asked questions, then saves** (600,000 rows, 96 to 384 MB): five writes were refused that a session just opened did (a calculated column, a calculated table, three refreshes); all five are done now.

- **What held much more than it said.** Values told apart by their keys (a join, `IN`, `DISTINCT`): lists and tables of keys, some 110 bytes a row, where 8 were reserved; they are reserved wherever they are made (`numbering_bytes`, `grouped_bytes`), so that a question is refused, or answered by halves, before it takes them.
  The place of each row of a `UNION` in all the tables under it, a list for each row: it is looked up when asked (`Order::after`).
  The cells of an expression kept for the next question: one list, reserved, and none for a part of the groups.
- **What could not be let go of.** The columns that the report's aggregations were made of, those that a job waiting for its turn was given, and any the background was working on when a save began.
- **What was asked too little.** Where the process held more than it had reserved, the sessions were asked for less than was missing (`Reservation::grow`).
- **Not seen**: Windows and macOS; the container image; 30 million rows. A column of three million different texts read for the first time still takes 190 to 330 MB under a limit of 128, which the margin of a pod holds.
