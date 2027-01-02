# Storage engine

BIcraft evaluates DAX in two layers, as Analysis Services does: a **formula engine** (the DAX
evaluator, `crates/engine/src/preview_eval*.rs`: filter contexts, `CALCULATE`, context
transition, time intelligence, table functions) and a **storage engine** that answers its
"scan, filter, group, aggregate" requests over the compressed VertiPaq columns. Before it, each
aggregation scanned its whole table in its own filter context, so a `SUMMARIZECOLUMNS` cost
cells × rows; now one grouped scan answers every cell. Results are identical to the per-cell
path (the reference), which stays in the code and runs whenever a request cannot be split exactly.

What is still worth optimizing, ranked and measured in December 2026:
[design-engine-review-2026-12.md](design-engine-review-2026-12.md).

## Design decisions

- **Our own engine, not DuckDB or DataFusion at its core.** Both were considered and refused:
  they bring C++ (DuckDB) or a large dependency tree (DataFusion, Arrow) where the project keeps
  pure, safe Rust without C/C++; they would hold a second copy of the data in their own format
  (Arrow or DuckDB columns) next to VertiPaq's, where scanning the VertiPaq segments as they are
  costs no conversion and no extra memory; and DAX's semantics (blank rows of relationships,
  context transition, Currency arithmetic, first-seen orders, auto-exist) do not map onto SQL
  without a translation layer that would itself need the oracles. The kernels needed (filtered,
  grouped scans over dictionary codes) are small enough to own and to test against naive loops.
- **Formula engine over a storage engine, on compressed segments.** As in Analysis Services: the
  DAX evaluator keeps every semantic decision and asks for scans; the storage engine answers
  them over the segments VertiPaq wrote (bit-packed and RLE, read a block at a time, segment
  skipping), never over one code per row. A request it cannot split exactly goes to the per-cell
  reference path, which stays in the code as the oracle of the storage engine.
- **Three regimes, measured honestly.** *Start*: a fresh process that opens the file and
  answers. *Cold*: the data open, every cache emptied before each run (`dax.clear_cache`, the
  counterpart of Analysis Services' `ClearCache`), median of 3.
  *Warm*: the same query again. A statistic precomputed when a column is read and kept by
  `dax.clear_cache` (id ranges, per-segment sums of ids, the dictionary's tables) is a
  precomputation, published as such, never presented as a faster scan.
- **Caches never serve a stale result.** Every cache is keyed by the model's hash and the data's
  generation; results kept by expression text also by a fingerprint of every measure and by the
  filter context's content, and only for pure expressions (no clock, user, random value or
  `ALLSELECTED`). Each cache has an invalidation test (model edit, new data, `dax.clear_cache`,
  another session, a redefined measure, a moved clock, another outer selection), and the random
  differential test runs every query cold and warm. Three stale or wrong results were found that
  way and fixed: text-keyed caches that ignored a redefined measure, an expression cloned for
  analysis whose columns resolved by a reused address, and iterator results kept across a change
  of the clock.
- **The worst case first.** The bar is the worst case, not the median: every bench query, at
  every size from 10 k to 100 M rows and in each regime, answered, with zero value different from
  the reference results. `cargo xtask engine-bench check` fails otherwise; it is run at each
  milestone.

## Data: columns kept compressed

A column ([`ColData`](../../crates/engine/src/preview_store.rs)) maps each row to a code into its
table of distinct values (code 0 is blank, codes numbered in the order the rows first meet the
values). A column read from a VertiPaq backup (PBIX `DataModel`, PBIP `cache.abf`) is **not
unpacked**: it keeps its segments as the engine wrote them ([`Packed`](../../crates/scan/src/packed.rs)):

- bit-packed data ids (`XMRENoSplit<N>`: `64 / N` ids per word, a base id per segment),
- hybrid RLE segments (runs of one id, and runs of bit-packed ids in the sub-segment),
- consecutive ids (`XM123`),

plus one table from data id to code. Opening a column copies its segments' words (the compressed
size, one segment per task on the worker pool) and makes one pass over the ids to number the
distinct values in first-seen order: the segments are cut into one chunk of consecutive segments
per thread, each chunk lists its ids in first-seen order with their bitmap, then each chunk's
bitmap is replaced by the union of the chunks before it (one pass, in order) and the chunks drop,
on several threads, the ids an earlier chunk has; RLE runs count one step per run. Ids are taken
4,096 at a time: a block inside a range of ids all seen (a small dictionary, soon) only gives its
lowest and highest, the others go through the bitmap without a branch that depends on the data
(`note_new`, 2026-12-23). It
also records each segment's exact id range, for segment skipping, and its sum of data ids with
its rows of blank ids (small materialized aggregates, Moerkotte, VLDB 1998): a sum without filter
or grouping of a value-encoded column is read from them, one step per segment. These statistics
are computed when the column is read, belong to its encoding as its id ranges do, and are not a
cache: `dax.clear_cache` keeps them. The values stay in the column's `.dictionary` file from 262,144 of
them on, each decoded where it is read, the file itself read by the first query that needs a value: counting
or grouping ten million order numbers reads none (`preview_store_values.rs`, 2026-12-23,
[beyond-ram.md](beyond-ram.md#values-read-when-a-query-needs-them)). No array of one code per row is
built: the kernels unpack a block of 2,048 rows at a time into their own buffers. A column that
an evaluator path needs one code per row for is unpacked once, on first use (`Codes::plain`); the
micro-bench reports when that happens. Columns of literal tables and BIcraft's own data snapshot
are in memory (one code per row).

What queries derive from a column is kept with the column (`Derived`), shared by every query
over the same data:

- tables of the dictionary: value index, sort ranks, per-code numbers, Currency values and
  whole-number values, count of non-blank values, and the kinds of its values (some Currency,
  all Currency, all whole numbers);
- tables of the rows: rows per code of the whole column, and the first row of each code (read
  from the top of the column until every code that some row holds is met: a few blocks for a
  column of few values).

`dax.clear_cache` drops the tables of the rows and keeps the tables of the dictionary, which are
part of a column as Analysis Services keeps it in memory (its `ClearCache` does not drop
dictionaries either).

## Opening a large PBIX

A fresh process answers its first visual after `file.open` (ZIP read, XPress9 decompression of
the `DataModel`, ABF and `metadata.sqlitedb` parse) and the first query (the store's column index,
then each column the query reads). Measured at 10 M rows (91 MB part, 109 MB backup, 20 threads,
Windows), before → after (2026-10-25, `feat/open`):

| Step | Before | After | How |
|---|---:|---:|---|
| ZIP read of the stored `DataModel` | 48–53 ms | 11 ms | one allocation of the declared size instead of a doubling series; a stored part of 8 MiB or more read by positional reads on up to 8 threads (`bicraft-opc` `parread.rs`), each thread taking the CRC-32 of its piece, the pieces' CRCs combined and checked against the entry's |
| XPress9 decompression | 77–83 ms | 37–46 ms | one decoder thread per core instead of at most 8 (`docs/formats/xpress9.md` §7); output from a zeroed allocation (pages faulted in by the workers, not zeroed first by the calling thread) |
| Model (`metadata.sqlitedb`) | 3 ms | 3 ms | |
| First query: decompression again | 80 ms | 0 | `file.open` hands the backup it decompressed to the session's store ([`PreviewCache::seed_backup`](../../crates/engine/src/preview.rs)): the first query indexes it instead of decompressing the part a second time |
| First query: one column (`Montant`, 174 k distinct) | 20 ms | 14 ms | segments' words copied on the worker pool; first-seen ids joined by chunk bitmaps (above) |
| First query: `ClientKey` (1 M distinct) | 48 ms | 34 ms | same |

- **Which backup the store may take.** The handed-over backup is kept with the identity of the part
  it was decompressed from (sampled fingerprint, length and address of its bytes, which stay put
  while the package holds them) and is used once, only when the session's `DataModel` part is
  still that one; a new fingerprint (a save that rewrote the part, another file) drops it, and the
  store decompresses the part as before. Tests: `open_seed_tests.rs` (taken over by the first
  query, same answers without it, a backup recorded for other bytes is ignored, another file
  opened). A PBIT, a deferred part (over 4 GiB) or a backup read as a stream hands nothing over.
- **Memory.** Unchanged at the first query (the store holds the backup either way). Between
  `file.open` and the first query the backup is held once, where before it was freed and
  decompressed again.
- **Not done.** Overlapping the ZIP read with decompression (≤ 11 ms at 10 M).

### Only the blocks a query reads (2026-12-23)

Decompressing the whole `DataModel` was most of the first answer on four threads, for a query that
reads two or three columns. `file.open` now keeps a part of 2 MiB or more compressed (the backing
`compressed` of `dax.memory`'s `backup`) and decompresses the blocks that hold what is read: the
backup's header and directory, `metadata.sqlitedb`, then each column when a query first reads it.

- **How a range is decoded** (`RangedDataModel`, `crates/xpress9/src/dec_ranges.rs`): a block
  decodes on its own but for the matches that reach back before it. Those are recorded, then
  followed from the bytes asked for back to where they were copied from, in earlier blocks if need
  be, and only they are copied ([xpress9.md](../formats/xpress9.md) §7). The blocks of a
  column are kept until it is read, then 32 MiB of the last ones, 16 of them at most in blocks that hardly compress: a
  column that compresses well goes back through the ones before it, seldom to those, which are also the quickest to decode again. When its matches led back twice, the next blocks before are
  decoded several at a time, on the threads that would wait.
- **Several blocks on one thread** (G776, `decode_beside` in `crates/xpress9/src/dec_fast.rs`). Packed ids
  hardly compress: their blocks are long stretches of literals, each codeword's place known once the one before it
  is read, which leaves most of a processor's units idle. A thread decodes two such blocks in one loop, a few
  literals of each in turn (three or four were no faster); a block with many matches is decoded alone.
- **No copy between the blocks and the segments.** The bytes of a column stay in the blocks decoded (`Pieces`); the
  words of each segment are copied from there on the pool.
- **Numbers on a line** (`IdDecoder::linear`): the values of a value-encoded column of whole numbers or fixed
  decimals are computed from its ids, checked at the first and the last one.
- **Where the blocks are** (G852, 2026-12-28; `crates/xpress9/src/dec_cells.rs`). An envelope alone says where the next block is, which made a read of the disk for each. The files BIcraft writes with `BICRAFT_SMALL_BLOCKS=1` (off by default, [G990](../gaps-open.md#g990-files-that-say-where-their-blocks-are-to-be-opened-in-desktop-2026-12-28)) say it every 32 MiB ([xpress9.md](../formats/xpress9.md) §6.1.2):
  opening reads one place for each, and the blocks of 32 MiB are listed when one of them is read. Large dictionaries are in blocks of 256 KiB, for a short list to decompress less.
- **What stays whole.** Smaller parts, a PBIT, a deferred part, and a session under a memory
  budget, which writes the backup to a temporary file ([beyond-ram.md](beyond-ram.md)); a budget
  set later does the same from the compressed part.
- **Damaged files.** Nothing in a block says that its bytes are damaged: XPress9 has a checksum of its headers alone, and the package one
  CRC-32 for the whole part. A block that does not decode is an error of the query that reads it; whatever the
  range decoder does not read is decompressed whole by the reference decoder, whose error is shown.
- **The part stays in the file** (G263, `preview_store_part.rs`). `file.open` does not read the
  `DataModel` part into memory: the package keeps where it is, and the store reads each block's bytes
  from the file when it decodes it. Smaller parts are read as before.
- **The CRC-32 is taken beside the first answer, not before it.** Every read takes the CRC-32 of the
  pieces of 64 KiB it reads; a thread reads the others and leaves the disk to a query that reads. All of them together must give the package's. The
  thread starts once the blocks are listed: finding their headers while it read took ten times as long. A header is read alone, and compared
  with its piece at the end. A save compares the CRC-32 as it copies the part.
- **What an answer waits for** (G951, 2026-12-28). By default for the check of what it read, where the file allows it: `known,read`, [below](#only-the-blocks-a-query-reads-2026-12-23); else, and always with `BICRAFT_CHECK_LATER=0`, for that of the whole part.
- **The wait is at the end of the evaluation** (G776; `State::settle_later`, `State::settled` in `preview.rs`): the
  columns are decoded and scanned meanwhile, by a query or a visual. No answer leaves before the part was found
  right; when it is not, everything read or computed from it goes and every question gets the error. An answer that waits for nothing
  else reads what is left on four threads (G852).
- **`BICRAFT_CHECK_LATER=1`: answers first** (G852, 2026-12-26; off by default). The wait makes the first question read the whole file, whatever it asks. With this
  setting it reads its own blocks alone. The others are read 4 MiB at a time once nobody has asked for anything for two seconds, or after a minute, then half of the time.
  - **What that gives up.** A file damaged on the disk before it was opened, in bytes that still decode, may give a wrong value in the answers of the
    first seconds. When the check finds it, every question from there on gets the error, which says that the answers before it may be wrong.
    A program that asks one question and ends is not told.
  - **What still waits**: whatever is written to a file (a save, a refresh, a backup moved to a temporary file), and a part decompressed whole.
- **`read`: answers first where what they read says it is right** (G951, 2026-12-28; on by default). The blocks BIcraft writes say the checksum of their bytes
  ([xpress9.md](../formats/xpress9.md#61-compression-modes-framingplanmode)). When every block decoded so far had it, an answer waits for nothing else; when one said nothing (a file of Power BI Desktop or of an earlier BIcraft), it waits for the
  whole file.
  - **What that gives up.** Damage where nobody read is said when the rest was checked, not before the first answer. No value comes from damaged bytes.
- **`known`: a file checked before answers at once** (G951; on by default; `preview_store_known.rs`). When a check finds a file right, the CRC-32 of each piece of 64 KiB of its `DataModel` is kept, with the file's
  length, time and system mark, in `checked-files` in this user's cache folder (`BICRAFT_CHECKED_FILES` names another, or `off`; [What is kept on this computer](#what-is-kept-on-this-computer-cratesenginesrckept_herers-2026-12-28-g976)). The next opening of the same file, whoever wrote it, compares each piece it reads
  with the one kept, and checks the whole again behind. Where the chunks start is kept too, which spares a read of the disk for each 2 MiB. A file never seen, or changed in any way the system shows, is checked first.
  - **What that gives up.** The same as `read`. A program of the same user that writes both the file and the record is not stopped, but it could as well write a file whose own CRC-32 is right.
  - A record cut, damaged, of another file, or in a folder others may write in says nothing. One whose file gave another piece is removed, and every question gets the error from there on.
  - `known,read`, the default since 2026-12-28 (the maintainers' choice), answers first in either case.
- **What the file says of itself without these** is not enough (24 bits drawn in the data of one file written before, one changed at a time): the size of a block told 3, the least and greatest id of a segment 3; 6 changed an index or a
  hierarchy no question of the trial reads, and 12 gave a row or a few another id of the same segment, which nothing in the file contradicts.
- **A file changed by another program** gives an error, never other values: by its size and
  time, compared after each read, and by the pieces' CRC-32. With `BICRAFT_CHECK_LATER`, when only the system's own mark of the file changed (its number and the time of its last change
  on Unix, its creation on Windows), the whole part is checked before the answer. What was decoded before the change is still
  answered. After BIcraft saves the file, the store reads the part where it now is (`rebind`); a check that meets the save
  finds nothing and is tried again.
- **Only what the first answers use** (G852, 2026-12-27). What a first question decoded or made and did not use was most of what it still waited for.
  - *The columns a question names are read together* (`read_together` in `preview_eval_readied.rs`): their blocks are decompressed at once, on every thread, by lots of 48 MiB of blocks, then the columns are made side by side. One that no branch taken reads is made too. Under
    a limit on memory it is done for what a quarter of the budget holds, reserved first; the others are made when they are read, as before.
  - *The report's first page* (`preview_first_page.rs`): the blocks of the columns its visuals name, their measures and the relationships between their tables are decompressed as soon as the layout is read, one lot at most. Nothing is made of them until a question asks, and they are let go after five seconds.
  - *Numbers whose place is not asked for* (`Values::later`, `Numbering` in `crates/scan/src/firstmet.rs`). The value of a number on a line over its id needs no dictionary and no code: a sum, an average, a count, a list ordered by it read the ids. The distinct values, and the code of
    each, are found when a question groups, filters or counts by them. Until then the column takes the memory of its packed ids.
  - *Many ids numbered on every thread* (`first_met`). The rows are dealt by ranges of ids cut from a sample, each range is sorted alone, a bit marks the first row of each id, and the codes are the ranks of these rows: those that reading the rows in order gives, which `firstmet.rs` compares on
    random columns.
  - *The texts of a short list* (`some_values` in `crates/vertipaq/src/some.rs`). Up to 1,024 texts of a dictionary of 4 MiB or more are read from their own pages: the handle of each says its page and place, the pages are found by their own headers, looked for where the page's number says it should start. When their blocks are more than
    half of the dictionary, after three such lists, or when a page is not where it should be, the dictionary is read whole. What a list orders its ties by is read whole too.
  - *A relationship between whole numbers* is indexed on every thread; keys that follow one another need no table.
  - *The check of the whole file* starts once the model is read, in pieces of 4 MiB on two threads, four when an answer waits for nothing else, and is awaited once, at the end of the evaluation: a dictionary read half-way no longer waits for it.
- **Only the rows shown, only what is asked** (G852, 2026-12-28).
  - *A list reads what it shows in its rows alone* (`preview_eval_shownrows.rs`, `preview_store_fewrows.rs`, `row_ids` in
    `crates/vertipaq/src/rowids.rs`). `TOPN(100, SELECTCOLUMNS(Sales, …), [amount], DESC, …)` needs every row of the column that orders it first, and a hundred
    of the others: their blocks are decompressed together, the ids of the rows taken out of their words, the values out of the dictionaries, which are not opened.
    No segment is copied, no id numbered. A later key of the order is read in the rows that tie. What a column gave is kept for the same list; other rows of
    it read the column whole. For a query of one `TOPN` of 512 rows at most over `SELECTCOLUMNS` of columns of a table, filtered or not; a filter's columns are read whole.
  - *A relationship between texts is read from the file* (`preview_store_joins.rs`). A backup holds the index of each relationship (its `R$` table): the row of
    the other table for each data id. It is a few MiB, where matching the keys reads both dictionaries and hashes every text. It holds for the columns of this backup and the language
    its model had; anything else (a table refreshed, another culture, an index that names a row the table has not) has its keys matched as before. It is read beside the columns.
  - *The blocks of some columns are decompressed while those before them are made* (`read_together`; `decode_ahead` in `crates/xpress9/src/dec_ranges.rs`): what is
    being decoded is waited for by who reads it, and nothing else is.
  - *A column whose ids are far apart from 2^18 on* (2^23 before) is numbered when a code is asked for; one whose dictionary numbers its values as the rows meet them is told so
    from 2^15 values, where it took a sixteenth of the rows.
  - *A few texts are looked for among those of the file* (`preview_store_sought.rs`). The values a `TREATAS` lists for a text column of 2^18 values or more are compared with the first
    sixteen characters of each, in one pass on every thread, and those alike read whole. The table that finds any text hashes every one first. What was found is kept; past sixteen different texts, or in a language whose texts
    are alike in more than case, the table is made as before. The column's dictionary is decompressed with its ids.
- **Memory.** 117 MB at the peak of a first answer over 10 M rows, 309 MB when the part was held
  twice (the package's and the store's).

## Kernels: `bicraft-scan` (L0)

[`crates/scan`](../../crates/scan/src/lib.rs) is a safe-Rust crate of scan kernels. It depends on `rayon-core` for its worker
pool (see "Worker pool" below) and, on x86-64, on `fearless_simd` for its vectors ("Vectors"):

- `Col`: a column's codes, in memory or `Packed`;
- `Selection`: the rows visible in a filter context, as a conjunction of `allowed[code[row]]`
  predicates (one bitmap per column, over its dictionary) and row masks;
- `Key`: dense group numbers from the codes of the grouping columns, each through an optional
  lookup table (a fact's foreign-key code → a dimension column's code);
- `Sink`: per-group state fed one selected row at a time: row counts, blank / non-blank counts,
  exact `i128` sums of whole or Currency values, min / max sort
  ranks, distinct-code bitmaps, (group × code) histograms, first row per group, row counts with
  a first row (`Tally`);
- `real_sums` (`reals.rs`): the exact sums of doubles by group (see "Sums of doubles" below), given as `Sums`;
- `SumScan` (`sums.rs`): the exact sums of compressed columns by group, read by data id (see "Grouped
  sums" below), given as `Sums`;
- `scan` (over a selection), `scan_groups` (radix-partitioned for high cardinalities),
  `scan_list` (over a list of rows), `filter_list`, `mask`, `rows`; `Packed::counts_parallel`
  (rows per code of a whole column, one step per RLE run).

Each scan first builds a **plan**: for a compressed column, the operation's per-code table
(allowed codes, group lookup) is composed with the column's id → code table once, so the inner
loop reads the unpacked data ids and looks them up directly. Bit-packed ids are unpacked a whole
word at a time by a loop specialized for each VertiPaq width. A block of a predicate column that
lies in a segment whose exact id range holds no allowed id is skipped without unpacking it
(**segment skipping**: a date filter on a fact loaded by date reads only the segments of those
dates), or in a zone of 64 Ki rows of it whose ids hold none
(zone maps, "Column-store techniques"); a block where no row is left is not unpacked further.

The tables a plan composes have an entry per data id: for a key column of millions of values, they are
made by the worker pool (`pool::filled`, 2026-12-23), as are the codes a dimension's filter leaves of
that key (`propagate_codes`), the group of each of its codes (`build_lut`) and the row of another table each
row reaches (`rows_via`). On one thread they took up to half of a query on a customer dimension of
2 M rows. The codes a filter leaves are tested as a range when they follow one another, else as bits
(`allowed_ids`): the data ids come in no order of the codes, and a byte per code is read from
memory where a bit is in cache.

Execution is **morsel-driven** (Leis et al., SIGMOD 2014): rows are cut into 64 Ki-row morsels
taken by the workers from a shared counter; each worker filters 2,048 rows at a time into a
selection vector (vectorized execution, Kersten et al., VLDB 2018) and feeds its own sink; sinks
are merged at the end. It works on the compressed representation directly (Abadi et al., SIGMOD
2006). Threads: `BICRAFT_SCAN_THREADS`, else the machine's parallelism, fewer below 64 Ki rows
(one morsel; more where waking a worker is slow, see "Worker pool") per thread, none below
128 Ki rows, or when the sinks would exceed 1 GiB together. A
grouping whose state per worker would exceed 8 MiB (one group per customer) is
**radix-partitioned** by group: the workers route each selected row's (group, value) to
partitions of 256 KiB of state, then each partition is aggregated by one worker in cache and the
partitions are joined in order.

### Worker pool

Every parallel loop of the storage engine runs on a persistent worker pool
([`crates/scan/src/pool.rs`](../../crates/scan/src/pool.rs), `rayon-core`). That covers the scans
(`morsels`, both phases of `scan_groups`, `mask`, `rows`, `filter_list`), `Packed::new` and
`Packed::counts_parallel`, and the engine's parallel column decoding (`decode_parallel`,
`first_seen_ids`). Before the pool, each of them started and joined its own threads with
`std::thread::scope`, which costs 1.1–1.5 ms per 20-thread scan on Windows (0.1 ms for one
thread). That cost is why a thread was only started per 512 Ki rows, so every scan under
~1 M rows ran on one thread. Waking the pool's parked workers costs 3–13 µs
(`pool_start_cost`; two Windows runs, before and after the fan-out below):

| Tasks | Scoped threads | Pool |
|---:|---:|---:|
| 1 | 115–129 µs | 0.0–0.1 µs |
| 4 | 293–334 µs | 2.9–4.2 µs |
| 10 | 619–797 µs | 4.3–4.6 µs |
| 20 | 1,140–1,539 µs | 5.6–12.7 µs |

- **One module.** Nothing else names `rayon-core`. The kernels call `pool::run` / `map` / `each`
  (run task *i* for *i* in 0..n, the caller running task 0), so the pool can be swapped without
  touching a kernel. `rayon-core` keeps its `unsafe` inside; our crates stay
  `forbid(unsafe_code)`.
- **A team for each loop** (2026-12-24, G734). A loop holds a team of workers while it runs, one worker less
  than the scan threads (`BICRAFT_SCAN_THREADS`, else the available parallelism), because the calling
  thread works too. Teams are started when first needed, eight at most. There was one pool for every query
  before: the tasks of a short query stayed in its queue until the workers had ended the long scan in front
  of them. Now two queries have a team each and the system shares the processors between their threads. The
  more loops run at once, the fewer workers the next one takes: all of them alone, a share of them beside
  others, none when each thread has a loop already (`helpers`). `pool_a_short_loop_does_not_wait_for_a_long_one`
  holds every worker of a loop until three others have ended.
- **Tasks by turns.** The threads of a loop take its tasks from a counter. A loop of a hundred tasks of
  unequal cost hands out three jobs, not a hundred. Rows are cut into a few pieces for each thread
  rather than one, since a filter, a zone map or a skewed key makes equal pieces cost different times.
- **Fan-out.** The caller wakes one worker, which wakes the next while each starts to work: about
  log2(n) wake-ups in a row instead of n. That matters where a wake-up is slow (~70 µs in a WSL 2 VM,
  against a few µs on Windows).
- **Awake between loops.** A query is a chain of loops with little between them. A worker that ends one
  looks for the next for 80 µs before it parks, giving its processor to whoever asks meanwhile, and the
  caller waits for the last tasks without parking either.
- **Nested loops** stay in the team of the loop they are in; a worker between two tasks of the outer loop
  takes theirs.
- **No loop under a lock that a task may wait for** (2026-12-26, G863). A task that makes a value kept in a `OnceLock` by
  a loop waits for the workers, which may all wait for that value; and a worker that waits for its loop takes other tasks,
  which may ask for the same value. The question never ends. `scan` and `engine` therefore fill a `OnceLock` by
  `pool::Once::once` alone: inside a loop, the loops of what makes the value stay on its thread (`pool::alone`). Their
  `clippy.toml` refuses `get_or_init`. Where others can do without the value, the first one makes it with every
  worker, under no lock, and they count for themselves (`Counted::all`, the counts of many groups).
- **Background job.** The aggregation build's thread (`pool::set_background`) sends its loops to a
  small pool of its own, sized for `BICRAFT_AGG_THREADS` (a quarter of the threads). A query's
  scans never queue behind the job's. `pool_foreground_latency_under_background_load`: a
  1 M-row grouped scan takes 1.07 ms alone, 1.06 ms while a loop of 32 M-row scans runs on the
  background pool (median of 60; 1.05 / 1.05 ms in a second run).
- **Panics.** Each task is caught. A failed task makes a scan return `None` as before, and the
  kernels that return rows or counts (`mask`, `rows`, `filter_list`, `Packed::new`,
  `counts_parallel`) redo the whole work on the calling thread rather than answer with a part
  missing. Before, a failed chunk was silently dropped there. The pool's workers survive
  (`pool_task_panic_is_a_failure_not_a_crash`).
- **Told to stop** (2026-12-28, G960). A question answered by the plan by blocks runs under a `pool::Stop`: the caller's flag, the
  time it has, `dax.cancel`. Every thread of a loop asks it between two tasks and every 64 Ki rows of a scan
  (`pool::read`); a loop on one thread asks it every 8,192 steps (`Looks`, `.looking()`). A loop that is stopped gives nothing: the
  stack unwinds to `pool::stoppable`, by `resume_unwind`, without a message or a hook, so that no part of a table is taken for the table, a
  value made once (`OnceLock`) stays to be made, and no caller has to tell a stop from an answer. The rule for whoever writes under it:
  what others will read is put in its place whole, after its last loop, never taken out while a loop runs; `pool::unstopped` is there for what cannot
  be. A loop started while the stack unwinds (by what is dropped) runs to its end. In the browser, where a panic ends the program, nothing is
  stopped so: the evaluation looks at its time between operators, as before.
- **Thresholds**, re-tuned with the kernels' micro-bench at 50 k – 2 M rows, 20 threads, sweeping
  the rows per worker from 512 Ki down to 16 Ki (`BICRAFT_SCAN_ROWS_PER_THREAD`,
  `BICRAFT_SCAN_PARALLEL_MIN_ROWS` override them for such sweeps). One worker per 64 Ki rows (one
  morsel) is the knee on Windows. At 1 M rows the filtered grouped sum drops from 6.2 to 1.2 ms,
  the compressed one from 7.7 to 1.1 ms and `sum_by_id` from 2.7 to 0.5 ms. Going below one
  morsel gains nothing, and under 128 Ki rows (two morsels) a scan stays on its thread as before.
- **What the workers hold** (2026-12-24, G734). A worker with a state of its own has to clear it, and it is then
  merged: that was counted as two rows' work for each byte, and the states were merged by one thread, so a
  histogram of 140,000 values was counted by one thread over a million rows. The states are now merged by
  all the workers, a part of the slots each (`Sink::merge`, in the order of the rows where it matters), and
  a row is worth 8 bytes. A state too large for that is cut in partitions, a histogram by value and not by
  group: eight groups of 140,000 values made one partition, added by one thread. New memory is written
  for the first time by the workers (`pool::concat`, `pool::filled`): each page costs some 0.6 µs on a
  virtual machine, several times the copy.
- **Rows per worker follow the wake-up cost.** In WSL 2 a wake-up round trip takes ~90 µs,
  against ~1 µs on Windows, and there 128 Ki rows per worker beat 64 Ki. In the engine bench at
  1 M, Q15 / Q20 took 2.6 / 1.8 ms at 64 Ki, 1.9 / 1.1 at 128 Ki and 1.6 / 1.5 before the pool.
  The first scan big enough to ask therefore times a few two-task loops
  (`pool::wake_round_trip_ns`). A worker then gets at least that many rows as the round trip
  lasts in nanoseconds (the cheapest scans read about a row per ns), as a power of two between
  64 Ki and 512 Ki: 64 Ki on Windows, 128 Ki in WSL 2. The cheapest loops (`mask`, `rows`:
  ~2 G rows/s on one thread) take at least 256 Ki rows per worker: in WSL 2, at 64 Ki, waking
  15 workers cost more than `mask`'s whole single-threaded pass over 1 M rows (1.2 against
  0.4 ms). Morsels did not change (64 Ki rows), so `scan_ordered`'s reduction order, and the
  bits of double sums, are the same as before.

### Grouped sums: one word per group (`sums.rs`, 2026-12-23, G31)

The integer sums of compressed columns (`SUM` / `AVERAGE` of Currency and whole numbers, several columns
of one table in one pass) are the cold storage-engine time of grouped visuals. Q03, Q04, Q05 and Q17 of
the bench do almost nothing else.

- **One addition per row.** A group's sum and the number of its values share a 64-bit word, the sum in
  the low bits, the values counted above. A row adds its data id (value encoding: the value is an affine
  function of the id) or, read from a table by id, its value less the column's smallest, in both cases
  with a one above; a blank adds nothing. The kernel before it added to a sum and to a count of rows, or
  of blanks, in two arrays.
- **Exact.** The bits are shared so that a word takes the most rows: 2 M of 21-bit ids, 65,535 of 32-bit
  ones. A worker knows how many rows its words may have been given and empties them into 128-bit totals
  before one could overflow. Values too far apart to be counted beside (more than about 2^38, or 2^32
  when thousands of words are emptied together) are summed in two halves of 32 bits, a word each.
  Integer additions do not depend on their order: the copies, blocks, ranges and workers may add in any
  order, and the result is the same on any number of threads. Double sums have
  [a scan of their own](#sums-of-doubles-cratesscansrcexactrs-realsrs-2026-12-24-g772).
- **Totals in 12 bytes a group** when the sum of every row cannot pass 64 bits, known from the farthest value
  before the scan, 24 otherwise (2026-12-24, G750): what a scan by many groups gives when its words had to be
  emptied, or the values took two.
- **Tables of values in 4 bytes** an entry when the values are less than 2^32 apart (amounts up to
  429,000.00), which keeps a dictionary of 175,000 amounts in a worker's cache; 8 bytes otherwise.
- **Groups found at the end.** With one grouping column of 128 to 4,096 data ids (the days of a
  calendar, 1,000 products), the ids number the words: nothing is looked up per row, and each id's word
  is added to its group's when the scan ends. A year and a month read from one date are one column in
  this.
- **Groups looked up in the loop** otherwise: the ids of one or two grouping columns go through their
  tables where the row is added, not into a list of groups first. Three or four columns are looked up in
  one loop that lists the block's groups, and so are one or two when several columns are summed: each then
  reads the list (2026-12-24, G722; before, a pass over the block for each key, and the lookups done again
  for each column).
- **Lengths the loops know** (2026-12-24, G722). A key's table is lengthened to 4,096, 65,536, 262,144 or
  1,048,576 entries, past every id its column holds, when the scan has four rows for each
  entry, and a worker's words to 256, 8,192 or 131,072: an id or a word
  masked to that length needs no test, and the loop keeps fewer numbers at hand. A sum by two keys takes
  14 instructions a row instead of about 20 (counted in the compiled loops). A column with ids past its table
  keeps the tests (`Plan::pad`, `add_each`).
- **Four copies of the words** (row `i` of a block adds to copy `i % 4`) under 64 words (128 before 2026-12-24). Rows of one
  group in a row then add to different copies, so an addition does not wait for the previous one through
  memory (store-to-load forwarding). With more groups, consecutive rows seldom share one.
- **Columns in runs.** A column that lies in one run over the coming blocks is not added row by row when
  another column counts the rows meanwhile: its value times each word's new rows is added once, where
  the run or the morsel ends. That costs two readings of every word, so it is done only when the rows
  are more (`worth_a_stretch`). It was decided block by block before, which left out groupings of more
  than 1,000 words.
- **No branch for a filter.** In a block a filter thins, a dropped row goes to a word past the groups,
  which is never read, instead of a branch per row.
- **Padding.** Each worker's words have 16 unused ones on each side. Without them, small vectors
  allocated by different workers shared cache lines, and their additions bounced the lines between cores
  (false sharing).

**Many groups** (one per customer). Past 512 KiB of words (65,536 groups of one column), a worker would
add outside its cache. The rows are first sorted by ranges of 16,384 groups, whose words take 128 KiB
(more groups when that makes over 128 ranges, down to 4,096 when it makes fewer than four for each
worker):

- **Sorted a few morsels at a time.** A worker counts a morsel's rows per range, then writes each row, 8
  bytes (its word in the range, its data id), at its place. The buffers, 512 KiB a morsel, are reused
  from one morsel to the next: a page touched for the first time costs about a microsecond, more than
  sorting the rows it holds.
- **No common step.** As soon as its morsels are sorted, a worker adds them, range by range, to the
  words the workers share. Each begins with another range, leaves one that another worker holds for
  later, and gives up its turn, without sleeping, when every range left is held.
- **The key's data ids number the words**, whatever their number. The column's code, which numbers the
  groups, is a permutation of a million entries read at random: it is now read once per customer, at the
  end, and not once per row.
- **The result stays in words**: `Sums` holds 8 bytes per group and gives the sum and the count when
  asked, where a 128-bit sum and a 64-bit count took 24. It falls back to those when a word had to be
  emptied or when several data ids make one group.

**Unpacking.** The fields of a word are taken two at a time, one in each half of a 64-bit number, to
which the base id is added and which is stored at once (`fields`).

**Measured** (`kernel_micro`, 10 M rows in segments of 2^20, the release builds before and after by
turns, medians of seven rounds, a Linux machine of 4 threads with nothing else running), in ms:

| Shape | 1 thread | 4 threads |
|---|---:|---:|
| Q03: one column by category | 21.9 → 13.7 (×1.60) | 5.73 → 3.64 (×1.57) |
| Q04: two columns, one in runs, by month | 30.3 → 21.1 (×1.44) | 7.99 → 5.46 (×1.46) |
| Q05: one column by two keys | 40.8 → 27.6 (×1.48) | 10.5 → 7.14 (×1.47) |
| Values read from a table, by category | 28.7 → 15.9 (×1.81) | 7.65 → 4.49 (×1.70) |
| Q16: a column in runs, by product | 17.0 → 9.21 (×1.85) | 4.40 → 2.40 (×1.83) |
| Q10: a year, by day | 25.9 → 14.6 (×1.78) | 6.68 → 3.88 (×1.72) |
| Q08, Q09, Q15: under filters | ×1.03–1.26 | ×1.03–1.25 |
| Q17: by customer, a million groups | not compared | 53.6 → 18.4 (×2.9) |

By fewer groups on 4 threads: ×2.7 for 400,000, ×1.9 for 100,000, ×1.6 for 60,000, ×1.35 for 20,000. An
id of 10 bits is unpacked in 0.19 ns instead of 0.33. Whole queries, and the memory they take:
[benchmarks-log.md](../history/benchmarks-log.md#grouped-sums-in-one-word-rows-as-text-2026-12-23).

**Tried and dropped.** Every group in each worker past 65,536 groups: as fast at 60,000, 1.2 to 2.3
times as long from 130,000 to 300,000. Ranges of 8,192 groups for a million (122 ranges instead of 62):
a third longer, each worker writing to more places than the first level of its address cache holds.
128-bit sums and counts written for each customer: 20 of the 37 ms the scan then took, in first touches
of 24 MB and in checked 128-bit products (a product of two 64-bit numbers, which cannot overflow, is one
instruction).

**What a filter leaves** (2026-12-23). Four cases read less than a block of every column:

- **One group, a filter** (a total under a slicer): no group number is written. The value of a
  dropped row is masked to zero and the kept ones add in registers.
- **A range of ids.** A predicate whose allowed ids follow one another (`>=`, a year of sorted
  dates) is one comparison per row instead of a lookup.
- **A filter on the grouping's own column** (one year, by month, both from the fact's date) is
  part of the group's lookup: the ids it drops go to the dummy group (`Plan::fold_pred`), so the
  column is read once. Grouping columns that read one column of the table (year and month) share
  one lookup in the same way. Segments and zones without an allowed id are skipped as before.
- **Only the rows left.** A sum by group lists the rows a filter keeps of a block and reads its groups and
  values on those rows alone, up to seven rows in eight (2026-12-24, G720; a quarter before): a dropped row costs
  as much as another where it is added to a word. A total of value-encoded ids keeps its rows masked down to one row in 16, a
  total of values read from a table to one in three. A column is read one id out of its word
  (`Packed::gather_ids`) where at most one row in 12 is wanted, else unpacked whole and picked from.

**The other scans under a filter** (counts, distinct values, first rows, sums of doubles, histograms; 2026-12-23)
read a block the same way (`each_selected`): the rows left are listed and read alone, since a test per row is one the
processor guesses wrong as often as the filter changes its mind; where nine rows in ten are left, each is
tested, as before. How many are left is counted in each block.

**Vectors** (`crates/scan/src/wide.rs`, 2026-12-24, G720). The program is built for the oldest x86-64, whose vectors hold
four data ids. The loops that read a block are compiled twice more, for AVX2 (eight ids) and for the AVX-512 of
Ice Lake and later (sixteen), and the processor's own are chosen when the program runs: unpacking, a
condition (a range, or a table of up to 65,536 ids), counting and listing the rows kept, picking them, looking groups up, and
totals. They are plain loops the compiler turns into vectors, the same numbers on each. The
one step the language cannot check, calling a function compiled for more instructions, is inside `fearless_simd` (MIT
or Apache-2.0, already in the tree through the renderer), as `rayon-core` keeps the pool's: our crates stay
`forbid(unsafe_code)`. Other processors run the loops as they are built.

- **A loop that writes is a function of its own.** Written in the closure given to `wide`, the compiler cannot tell what it
  writes from what it reads, and makes no vectors.
- **Sums in 32 bits.** A block's ids are added in 32-bit lanes, as many rows at a time as cannot pass 2^32
  (1,024 of 22-bit ids), then in 64 bits: twice the rows in a vector.
- **A list without tests.** Eight rows at a time, the places of the rows kept come from a table by byte, and eight are
  written whatever is kept: no branch that depends on the rows, but where at most one in 16 is.
- **A condition on a list** reads a bit out of a table of words, sixteen at once with AVX-512. AVX2 machines read the table a row
  at a time, which was faster than their gather.
- **Few rows, found in the packed words.** Where a condition keeps a range of ids that few rows have, the 64-bit words of the
  packed column are compared field by field without unpacking them (`Packed::few_within`), and only the rows found are read.
- **Values kept with their column.** The table of values the sums of a column add (`ValueTable`) is made at its first
  sum and kept, counted in the memory of what the engine keeps.
- **Four copies of the counts.** The rows of a column of up to 1,024 data ids are counted by id, in four tables by turns, so
  a value that comes twice in a row does not wait for its own last write; the ids' codes are read once, at the end.
- `BICRAFT_SCAN_VECTOR_BITS` (128, 256) holds a measure to narrower vectors. The tests run the three.

The kernel's loops over a block's rows are functions of their own, never inlined
(`#[inline(never)]`, one call per block): inlined in the scan's one large function, each path added
to it changed how the compiler kept the others in registers. Measured in processor cycles, all the
versions in one process in random order: the four cases above cost every other shape 4 to 10 %,
and out of line those shapes take 6 to 14 % fewer cycles than before them.

Tests: `kernel_matches_a_naive_loop_on_random_shapes` (random
segment sizes and encodings, blanks in some segments only, value tables with and without other
invalid ids, one and two keys, a key in runs, few and many groups, with and without filters,
1 and 4 threads; `BICRAFT_KERNEL_CASES` for more), `sums_by_ranges_of_groups_match_a_naive_loop` (skewed
keys, one or two of them, several ids to a group, filters, tables of wide values, several columns, ranges
of 64 groups and up), `words_are_emptied_before_they_overflow` (ids near 2^32),
`sums_of_ids_past_64_bits_are_exact` (6 billion rows in three runs),
`a_scan_takes_the_room_it_is_given`, `ids_within_reads_the_statistics_exactly`, `kernel_edges`,
`run_columns_alone_match_a_naive_loop`, `blocks_of_ids_read_as_their_ids_at_every_width`,
`a_filter_and_a_sum_match_a_naive_loop_on_every_vector` (conditions that keep from one row to all, tables of every size, sums past 32 bits),
`a_range_of_ids_is_found_in_the_packed_words`, `a_few_ids_of_a_small_table_keep_their_rows`,
`rows_are_counted_under_the_codes_of_their_ids`, `a_kept_table_of_wide_values_serves_a_total_then_many_groups`.

### The least and the greatest by group (`crates/scan/src/ends.rs`, 2026-12-25, G824)

`MIN` and `MAX` by group read the rank of each row's value in the order of the column: its data id, the code of that id, then the rank of the code, two
tables as long as the column has values, met in no order.

- **A value-encoded column** has its ids in the order of its values: the least and the greatest id of each group are the answer, no table is read and
  the column is not ranked. The codes of the ids met are listed in order at the end (a bit for each, then the bits before each word).
- **Another column**, of at most a value for four rows: the ranks are written by data id first, one table to look into.
- A group is 8 bytes side by side. A blank's id is below the others': less the first one, it is larger than any.

### Blocks of one group (2026-12-25, G824)

Facts written day after day have thousands of rows in a row of one date, a run of the segment. Under a filter their rows were listed and
added one by one. A block (2,048 rows) in one run of each grouping column, or in at most eight runs of the only one, is now added as a total is: a vector at a
time, the rows dropped masked, or listed alone when they are few. Rows are counted without being listed at all (`Sink::COUNTS_ROWS`).
Tests: `ends_by_id_are_those_of_the_values`, `sums_and_counts_of_rows_in_order_match_a_naive_loop`.

### Distinct counts (`crates/scan/src/distinct.rs`, 2026-12-23)

- **By data id.** A compressed column's distinct data ids are its distinct values when no two of them
  hold the same one (`Packed::value_ids`, checked once per column): each row marks the id as it is
  unpacked, without looking its code up in the id → code table. Ids without a value become the blank
  once the rows are read. Any other column goes by code as before.
- **Bitmaps in parts.** Each worker holds bitmaps of its own up to half a byte for each row a filter is expected
  to keep, 5 MiB at most (2 MiB whatever the rows before 2026-12-24): merging them costs a time for each byte, the
  parts one for each row ([benchmarks-log.md](../history/benchmarks-log.md#data-nobody-tuned-for-2026-12-23)). Past that, the workers write each
  row's bit number to one of the pieces of 256 KiB the bitmaps are cut in, 8 Mi rows at a time, then
  each piece is marked by one task. The radix partitions they went through were ranges of groups:
  forty countries over two million customers made one partition, marked on one thread.
- **Lists in parts.** Where the bitmaps would pass 64 MiB, the (group, code) pairs are written to 256
  ranges that follow one another, of whole groups or, for a few large groups, of their codes; each range is sorted by one task,
  first by group, then the codes of each group. All the pairs were sorted together on one thread.
- **Lists by place** (2026-12-24, G728, `place_lists`). Where a group and a code of a range fit in 32
  bits, a row is written as that place, 4 bytes and not 8. A part is then sorted by marking its places
  in a bitmap, when it has a row for 256 of them, else by 11 bits at a time (a radix sort). The lists
  hold data ids when each has a value of its own, as the bitmaps do: the code of an id, read from a table of
  as many entries as the column has values, is looked up only for the lists somebody asks the codes of.
- **Long lists are not merged for a subtotal** (2026-12-25, G758, `long_lists`). Lists that hold more than a value for four rows are
  left alone: a scan of the rows by the subtotal's own groups costs less than merging them on one thread. Counting the rows' own
  combinations of group and value instead of listing them (numbers, no lists) was tried beside the lists by place, and took half as long again.
- **Counted and merged by every worker** (2026-12-24, G758): the bits of each group's bitmap, and the bitmaps of
  finer groups put together for a subtotal.
- **Groups that are attributes of the counted values** (the customers of each city, counted on the
  sales' customer key; `distinct_own`): a value is then in one group only. The rows are scanned
  without that column, and the values found are dealt out to their groups.

**x86-64-v3 (AVX2).** Choosing AVX2 code at run time (`#[target_feature]` with
`is_x86_feature_detected!`) needs `unsafe`, which the workspace forbids, so it is not done. A
second build profile (`RUSTFLAGS="-C target-cpu=x86-64-v3"`, CPUs since 2013–2015) is the safe
route. It is not shipped. Measured on the `exp/ideas` prototypes: the scatter-add does not
vectorize, so it brings ~10–20 % on the scans, mostly from unpacking.

## Requests: `preview_eval_storage.rs`

- **Predicates** (`pred`): the evaluator's masks for the scanned table become predicates: its
  own filters, and the filters of the tables that reach it through active relationships,
  propagated over codes (`propagate_codes`) rather than materialized per row. The other tables'
  masks are still the evaluator's (they are dimensions).
- **Aggregations** (`aggregate_storage`): a filter context splits into a **base** and **grouping
  filters**: single-code filters (a cell, a context transition, `T[c] = v`) and small code sets
  (up to 8,192 codes: time intelligence, slicers) on columns that map to the scanned table's rows:
  its own columns, or a dimension column reached by **exactly one** many-to-one path in the
  context's relationship state (the traversal mirrors `mask_from`; duplicate keys on the one side
  refuse the split). A filter that does not reach the scanned table is dropped (it changes
  nothing). One grouped scan under the base computes the aggregation for every combination of the
  grouping columns' codes; it is cached in the evaluation (key: aggregation, column, base filters
  by content hash, relationship overrides, grouping columns), and each request reads one group,
  or folds the groups of its code sets (sums, counts, min / max, bitmap unions, histogram sums).
  Exactness: the filters are a conjunction, and through a many-to-one path a fact row is visible
  under `code ∈ S` exactly when its related row's code is in `S` (unmatched rows: the blank row,
  code 0). A filter on the **rows** of another table (`FILTER(ALL('Date'), …)`, a running total) is
  a set of codes of that table's key too (`row_codes`): the column a relationship finds its rows
  by, when it holds one value per row and no blank, at most 8,192 rows (any number for a filter that
  keeps one row, as a context transition does, since 2026-12-24, G642), the virtual blank row being
  code 0. A row of a table also filters the tables it leads to; such a filter is left out when the
  rows kept of the table between them and the facts imply it (`without_implied`, G642): kept, each
  was one more grouping, lots × products where each lot has one product. It is read so once a table
  has met more than 16 different row filters in the evaluation (2 since 2026-12-23 where the scan
  has few groups, and tables of more rows when the facts have 8 for each: [limits that follow the
  data](#limits-that-follow-the-data)), so the few filters a visual repeats in every cell keep the
  scans without the key's
  groups, and only where folding a group per row of the small table reads fewer bytes than the
  facts have rows (`fold_bytes`): a running distinct count of 2 M customers keeps one scan per
  cell. Aggregations reproduce `aggregate` exactly: Currency and whole-number sums are exact
  integers (whole numbers only when every sum stays exact in a double); real-number sums and
  `MEDIAN` / `PERCENTILE` / `STDEV` / `VAR` read the rows of each value in every group ([rows per
  value](#rows-per-value-cratesscansrccountsrs-preview_eval_foundrs-2026-12-24-g490)), the
  reference's own arithmetic; sums of real numbers are exact and rounded once, as the reference's are
  ([sums of doubles](#sums-of-doubles-cratesscansrcexactrs-realsrs-2026-12-24-g772)), so to the same bits.
- **One value** (`preview_eval_onecell.rs`, 2026-12-24, G720): a query of one value under one filter context (a card,
  `EVALUATE ROW("x", CALCULATE([Sales], Sales[Quantity] >= 8))`) has no other cell to share a scan grouped by its
  filters' columns. A condition on the scanned table's own column stays in the base the first time and while it is the same,
  as one a measure writes is; another one on that column has the grouped scan made and kept as before. A
  filter on another table's column, a slicer's, is a grouping from the first query: the next value picked is read from
  what it kept. Tables under 128 Ki rows keep the grouped scan, as does whatever evaluates an expression for each of several
  rows or changes the filters twice.
- **The condition of a measure** (`Engine::conditions_apart`, 2026-12-24, G758): in
  `CALCULATE(DISTINCTCOUNT(T[a]), T[b] = 2)` by month, `T[b]` was a grouping column beside the month, whose bitmaps it multiplied by its
  values. Where they pass 4 MiB, a filter on a column of the scanned table that has been the same in every cell so far stays in the base;
  the first cell that has another one brings the grouping back, for one scan more.
- **Whole-column aggregations** (no filter, no grouping): sums, counts, min / max and distinct
  counts by one parallel scan; the aggregations that need every value (`MEDIAN`, `STDEV`, `VAR`,
  real-number sums) from the rows per code of the whole column, counted once (RLE runs one step
  each) and kept with the column, which then answer any aggregation of it in O(distinct values).
- **Direct paths**: a `SUMMARIZECOLUMNS` item, an `ADDCOLUMNS` item or an iterator body with
  context transition (`SUMX(VALUES(T[c]), [M])`, `RANKX(ALL(T[c]), [M])`) that is one aggregation
  (`AGG(T[c])`, `COUNTROWS(T)`, or a measure whose expression is one, without calculation groups)
  is computed for all its combinations or rows from one grouped scan, without a filter context per
  cell. `RANKX` and `ALL` tables are memoized in the evaluation.
- **The column rows are counted by** (`counted_col`, G776): a count of rows is asked of a column, any one giving the
  same. It is one the evaluation has read, else the smallest of those the table's relationships are by, which a count by
  groups reads too, else the smallest, never the table's first one for being first: in a new session that read a
  column nobody asked for.
- **Row iterators over a fact** (`FILTER(T, …)`, `SUMX(T, …)`, `AVERAGEX`, `MINX`, `MAXX`,
  `COUNTX`): when the expression reads only columns of `T` (and `RELATED` columns, through their
  foreign key), literals and pure scalar functions, it is evaluated once per distinct combination
  of those columns' codes (in a row that has it) and weighted by its rows: `SUMX(Ventes,
  Ventes[Quantite] * RELATED(Produit[PrixCatalogue]))` is 10 × 1,000 evaluations instead of N.
  `SUMX(T, …)` and `SUMX(FILTER(T, p), …)` over a model table (with `p` reading at most one
  column) never list the rows: the visible rows stay a selection, `p` is evaluated once per code
  of its column and joins the selection as an allowed-code bitmap, then one grouped scan counts
  the rows of each combination of the body's columns.
  The predicate is read on the first row of each code of its column (`first_rows`), visible or
  not, since only the visible rows are kept afterwards; an error there falls back to the visible
  codes alone.
- **Several sums of one table** (`prefetch_sums`): the direct items of a `SUMMARIZECOLUMNS` that
  sum compressed columns of the same table under the same filters and grouping are computed in
  one pass (`SumScan`: the selection and the groups once per block).
- **Counted groupings** (`count_grouping`): `COUNTROWS(SUMMARIZECOLUMNS(T[g], "x", SUM(T[c])))`
  (or `COUNTROWS(T)` as the item, a measure that is one of them, under `CALCULATETABLE` or not)
  is the number of distinct values of `T[g]` over the visible rows whose `T[c]` is not blank: one
  distinct-count scan, the grouping never built.
- **`RANKX(ALL(T[c]…), body)`** (`rank_values`), when the body transitions the row context (a
  measure, `CALCULATE`): the values ranked among are computed once, sorted, and every row's rank
  is a binary search. The context transition replaces the filters on the ranked columns, so they
  are left out of the key, and the table serves every row of the grouping. They stay in the key when
  `body` is a `CALCULATE` with a filter argument that reads data (`FILTER(Sales, …)`): filter
  arguments are evaluated before the transition, in the context `RANKX` is in (2026-12-23, G285).
- **Runs**: a block whose predicate column lies in one RLE run of one id is judged on that id
  (kept or dropped whole), a block whose grouping columns lie in runs has one group, and the sum
  kernels then take their loop without mask or groups (`Packed::run_through`). A grouping by one
  column whose block lies in runs (a store sorted within the segment) sums each run in a tight
  loop and adds it to the run's group (`Packed::runs_in`, `Plan::group_runs`), and a block of a
  value column in one run adds its value times the selected rows. A whole-column sum of a column
  mostly made of runs reads its rows per code (one step per run). Sums of values read through a
  table (hash-encoded columns) accumulate in an `i64` when the sum over every row of the table
  cannot exceed 2^62, else in an `i128`.
- **Groupings** (`combos_storage`), **visible rows**, **distinct values**, `ALL`: one parallel
  scan each, in the reference's order (first seen first).
- **`TOPN`** (`preview_eval_topn.rs`) reads its order keys from the table's columns when they are
  columns. The first key is read once into a typed array (exact Currency units, doubles for
  numbers and dates, booleans; text falls back to generic values); its `n`-th value bounds the
  candidates (a row after it on the first key is after the `n`-th row on every key), and only
  those few are compared on every key. Ties at the boundary are all kept (more than `n` rows),
  in sorted order, ties by position. A key of 256 Ki rows or more is read and bounded by shares
  on several threads: each share keeps its `n` best values in a buffer of at most `2n` whose
  worst kept value rejects the others ("Column-store techniques").
- **`TOPN(n, SUMMARIZECOLUMNS(…), keys…)`** (Desktop's table visuals) when the grouping has only
  group-by columns, filter tables and items that are one aggregation each, and every key is an
  item (`[name]`) or a group-by column: the groups and the items' values come from the grouped
  scans as `SUMMARIZECOLUMNS` computes them, the groups whose items are all blank are dropped,
  the selection runs on them, and **only the kept rows are built** (the grouping's table is not
  built or kept). When the grouping's table is already kept (another query built it), the
  generic path reads it. A query variable bound to a `SUMMARIZECOLUMNS` (Desktop's `VAR
  __DS0Core = SUMMARIZECOLUMNS(…)`) is evaluated on first use, at the query's top level, so a
  `TOPN` over it takes the same path; any other use evaluates it once.
  When the first key is an item and every item is a sum, an average or a row count (one number
  per group in its scan), **no value is built per group** (2026-12-10, G31): one pass by shares
  on the scan threads reads each group's values straight from the scans' sums and counts
  (`VecPlan::quick`), counts the kept groups and keeps each share's `n` best keys (a top-k with
  a threshold); their `n`-th bounds the candidates, which a second pass lists with their key
  (`quick_top`). The first pass keeps the best key of each 64 groups, so the second one reads again
  only the blocks that can hold a candidate (2026-12-23). Only the candidates' values are built. Another
  aggregation, an overflow or a NaN falls back to building every value, which reports what it reports.
- **One group-by column without filter** (`combos_storage`): a compressed column without a blank
  row holds every code `1..` (codes are numbered from the distinct values its rows meet), so its
  groups are listed without counting the rows per code.

### Grouped row iterators (`preview_eval_iterx.rs`, 2026-11-04)

The DataFusion test oracle (`exp/datafusion`, `docs/experiments/datafusion.md` on that branch,
use 4) found one slow shape: an iterator written as an item of a grouping,
`SUMMARIZECOLUMNS(Produit[Produit], "X", SUMX(Ventes, Ventes[Quantite] *
RELATED(Produit[PrixCatalogue])))`, took seconds at 10 M rows where the same `SUMX` without the
grouping (Q16) took milliseconds. The value was right. An item that is not one aggregation was
evaluated cell by cell. Each cell's iterator took the row-iterator path above, which costs one
scan of the visible rows, so 1,000 products cost 1,000 scans.

Now such an item (`SUMX`, `AVERAGEX`, `MINX`, `MAXX`, `COUNTX`, `COUNTAX` over a model table or
`FILTER(T, p)` with `p` reading one column, inline, in a measure, or under `CALCULATE` with
boolean filters `T[c] op constant` on tables that hold no grouping column) is computed for every
cell by one grouped scan:

- **The key.** It holds the grouping columns (their lookup tables from the fact's columns, as the
  grouped aggregations use them) and the columns the body reads. Parts that read the same fact
  column are **fused** into that column's own codes when it has fewer codes than their product.
  `Produit[Produit]` and `RELATED(Produit[PrixCatalogue])` both read `Ventes[ProduitKey]`, so the
  key has 1,000 groups instead of 1,000 × 1,000. Every part's code is then a lookup from the
  foreign key's code: no hashing per row.
- **Sums of exact products** (`grouped_terms`, `preview_eval_linear.rs`). `SUMX`, `AVERAGEX` and
  `COUNTX` of an expression made of `+`, `-`, `*` and parentheses over whole-number constants,
  columns of the table and `RELATED` columns holding whole numbers or Currency: it is expanded to
  terms, each a constant times columns, with at most one Currency factor (Currency × Currency is a
  double). See "Sums of products" below for when the sum of the terms is the row-by-row result.
  One factor of a term's columns of the table is summed by the grouped sum kernel (cached as any
  grouped scan, see "Caches between queries"); with no such factor, the rows are counted. The
  other factors are read once per group, and each cell adds its groups' sums times their factors
  in `i128`. The reference multiplies and adds the same integers exactly (doubles under 2^53, or
  Currency units), so the values are the same: Currency stays Currency, AVERAGEX of Currency
  rounds half away from zero, a blank factor (a blank value, or a missing related row) makes the
  product blank and it is skipped, and a cell with no product is blank. Past the bound, the next
  path runs. Overflows are then reported by the cells one by one, as the reference reports them.
- **Any other row expression** (`grouped_weighted`). One tally gives the rows and the first row
  of each (cell, body combination). The body is evaluated once per combination met. Each cell
  aggregates its combinations, weighted by their rows, in the order of their first rows,
  exactly as the per-cell path does (`weighted`). The results are the same bits as before, which
  the tests check. The combinations are numbered by their place in the product of the columns' codes, in a
  table when that is at most four times the key's groups, else by a hash of the place, and the pool sorts each
  cell's (2026-12-24): a hash of the list of codes was half of the time over two million combinations.
  When cells and combinations together make more than 2^22 groups, those the rows
  hold are numbered first (`preview_eval_numbered.rs`), and the tally is by their numbers. Putting the
  rows in their cells and sorting those of a cell by combination was tried beside it (2026-12-23): on
  data unlike the star it was as fast at best, and at worst past the time allowed where the numbers
  take 2.8 and 8.1 s, so one way is left (2026-12-24).
- **Not taken** (the cells one by one, unchanged): a relationship override in the context
  (`USERELATIONSHIP`, `CROSSFILTER`), a calculation group, a `CALCULATE` filter of another form or
  on a grouping column's table, more cells and combinations than rows and than 2^22 (2^22 of either
  before 2026-12-23), and any
  evaluation error, so that the error the reference reports is the one returned.

Measured with the micro-bench (`storage_micro`, the bench's star schema, sales columns
compressed in segments of 65,536 rows, 20 threads, release build), as A/B runs of the build
before and after this change, two interleaved rounds under `bench-quiet`. Cold = `dax.clear_cache`
before each of 3 runs, median; the speed-up is before / after. Warm answers were already kept
results (under 0.6 ms before and after).

| Query (cold) | 1 M before | 1 M after | Speed-up | 10 M before | 10 M after | Speed-up |
|---|---:|---:|---:|---:|---:|---:|
| O10 `SUMX(Ventes, Ventes[Quantite] * RELATED(Produit[PrixCatalogue]))` by product | 619 ms | 1.4 ms | ×440 | 3,237 ms | 4.2 ms | ×780 |
| `AVERAGEX` of the same and `COUNTX(Ventes, Ventes[Quantite])` by category × region | 193 ms | 3.3 ms | ×59 | 638 ms | 11.0 ms | ×58 |
| a measure that is the same `SUMX`, by month | 44 ms | 6.0 ms | ×7.3 | 226 ms | 14.3 ms | ×16 |
| `MAXX` of the same product, by product (weighted path) | 769 ms | 12.2 ms | ×63 | 3,586 ms | 14.9 ms | ×241 |
| `SUMX(FILTER(Ventes, Ventes[Quantite] >= 5), …)` by region, two categories | 7.2 ms | 2.8 ms | ×2.5 | 41.5 ms | 6.7 ms | ×6.2 |
| a double body (`… * 1.1 * RELATED(…)`), by product (weighted path) | 780 ms | 12.6 ms | ×62 | 3,624 ms | 16.0 ms | ×227 |
| E12 (`SUMX(FILTER(…))` and `SUMX(Ventes, Ventes[Quantite] * 2)` by category) | 12.6 ms | 2.0 ms | ×6.5 | 63.8 ms | 6.9 ms | ×9.3 |

The 22 bench queries and the other edge cases did not change: every cold median is within the
noise of the two rounds (±25 % at these sub-10 ms times), at 1 M and at 10 M, worst case
included (Q17 at 10 M: 101 ms before, 105 ms after). E15 is still slow (7 s at 10 M): one of its
items is `Ventes[Montant] * RELATED(Produit[PrixCatalogue])`, a Currency × Currency product
(a double), and the amount has too many distinct values for the tally, so its cells are still
computed one by one. 100 M rows were not measured: the micro-bench builds its data in memory as
values (about 20 GB at 100 M).

Tests (`preview_eval_iterx_tests.rs`): random queries over a random snowflake
(`grouped_iterators_match_the_reference_evaluator`: unknown and blank keys, blank values, Currency,
whole numbers and doubles, a chain of many-to-one relationships, filters on the fact and on the
dimensions, `FILTER` sources, `CALCULATE` filters, measures, `USERELATIONSHIP` over an inactive
relationship, text bodies that fail; `BICRAFT_FUZZ_SEED`, `BICRAFT_FUZZ_CASES`). Each query is run
by the reference evaluator, then by the storage engine without this path, then with it, cold and
warm. With the path, the answers are the same bits as without it, and equal to the reference. Other tests check
that each shape takes its path and that overrides and filters on a grouping column's table do
not (`grouped_iterator_shapes_take_their_paths`), that Currency values near the top of the range
overflow as the reference does (`grouped_iterators_overflow_as_the_reference`), and that new
dimension data, `dax.clear_cache` and a relationship made inactive give fresh results
(`grouped_iterators_follow_new_data_and_model_edits`). No new cache was added: the path reads the
grouped scans and lookup tables the session already keeps.

### Iterators shared between contexts (`preview_eval_itershared.rs`, 2026-12-24, G643)

The average of a pupil's averages, `AVERAGEX(Subject, [Average Mark])` for each pupil, where `[Average Mark]` divides
`SUMX(Mark, Mark[Points] * Mark[Weight])` by another iterator: the general evaluator opens a filter context for each
pupil, and each read the facts again, once for every iterator. An aggregation of a column was shared between such
contexts, an iterator only when its rows are added one by one.

- **What differs is taken out.** The filters of the context that keep one value of a column (`split_filters`, as for
  an aggregation) become grouping columns; the others stay, and tell one family of contexts from another with the
  iterator's text and the values of the variables it names. The iterator is computed for every combination of these
  columns that some row holds, by the [grouped iterators](#grouped-row-iterators-preview_eval_iterxrs-2026-11-04)
  above, and each context reads its own value.
- **A grouping inside a context** (the five subjects of a pupil) is read the same way: its columns join those of the
  context (`iterator_cells_shared`).
- **After a few contexts.** The first 4 are evaluated one by one, 16 when the combinations are more than one for
  16 rows, 64 for a grouping of sums of exact products, whose scans cost the least: only their number says that there are
  many. Waiting until the contexts had cost three passes over the table was tried and left: the averages of averages lost up to 0.5 s,
  and a visual whose contexts each show other rows still paid the pass over all of them, 55 ms over 1,000,000 rows.
- **Kept** with the results by expression text, under the same conditions (pure expressions, the measures' fingerprint), in at
  most an eighth of the cache and 1,048,576 values an iterator.
- **Not taken**: a table under 8,192 rows, a relationship override, a calculation group, a DirectQuery model; a context of
  its own whose iterator is a sum of exact products or is added row after row, which is shared already.

Tests: `preview_eval_itershared_tests.rs`, and averages of averages among the random queries of
[every fast path](#every-fast-path-against-the-general-evaluator-preview_eval_same_testsrs-2026-12-23-g285).

### Sums of products (`preview_eval_linear.rs`, 2026-12-22, G234)

A margin, `SUMX(Sales, Sales[Amount] - Sales[Quantity] * RELATED(Product[Price]))`, was evaluated
once per combination of the amounts, quantities and prices met, or once per row when those were
too many. It is now one grouped scan per term, added in exact integers. The sum of the parts is
the row-by-row result under these conditions, and any other expression takes the paths it took:

- **Exact.** The largest magnitude a row's value can have, and any value on the way to it (the sum
  over the terms of the constant times the columns' largest absolute values), stays under 2^52
  units; for whole numbers, so does that times the number of rows. No row overflows then, and no
  partial sum rounds. Where every term is a whole number by its type, a row's value only has to fit 64 bits
  (2026-12-24): the evaluator adds them exactly past 2^53 too. A total too large for Currency is the error the reference gives.
- **Blanks.** A product is blank when a factor is, a difference when both sides are: a row has a
  value when one of its terms does, and a blank term adds nothing. A constant term has a value in
  every row, so it counts the rows.
- **Types.** With Currency and whole-number terms, a row whose Currency terms are all blank is a
  whole number, and the evaluator adds rows of both types as doubles. A cell is given only when a
  Currency term has a value in every row, or no whole-number term has one.
- **Averages and counts** need the number of rows with a value. It is known when a term has a value
  in every row of the cell, or when a single term has any.
- **Not first** when a term's scan has more groups than there are rows (the cells times the values of a
  factor): the blocks are tried before (2026-12-24, G490).
- **Not taken**: doubles, `/` and any other function, `VAR` inside the expression, more than 8 terms
  or 8 columns in one. These are evaluated [by blocks of rows](#row-expressions-by-blocks-preview_eval_blocksrs-2026-12-23-g234).

The items of a grouping get it for every cell at once (above). A cell evaluated on its own (a
visual's measure, `CALCULATE`) gets it too (`terms_total`): the filters on columns of few values
become grouping columns of the scans, as for a plain aggregation, so the first cell of a visual
computes the sums of all of them. The sums are kept with the grouped scans, under their terms; the
keys they are known not to answer are remembered, so that the next cell does not try again. The
query detail (`dax.evaluate {detail: true}`, the Performance analyzer) lists such a sum as a
`terms` request, its scans inside it. DirectQuery tables are computed from the rows read, or
folded to the source, as before.

Measures: [benchmarks-log.md](../history/benchmarks-log.md#margins-and-running-totals-2026-12-22).

### Row expressions by blocks (`preview_eval_blocks.rs`, 2026-12-23, G234)

`SUMX(Sales, Sales[Qty] * (Sales[Price] - RELATED(Product[Cost])))` over doubles, a margin divided
by the amount, a body with `VAR`: the evaluator visited every row, on one thread, when the columns
read had more than 4 M combinations of values or the body a `VAR`.

- **A program over blocks.** The body becomes a list of operations, each over the values the
  earlier ones left for 1,024 rows, on the worker pool. An operation is the evaluator's own
  function on the same values (Currency's rounding and types, blanks, dates), with a direct form
  for two numbers. A column is a table of its values by code, `RELATED` the same through the key;
  a part that reads one column of at most 65,536 values and holds another function (`YEAR`, a
  comparison of texts) is evaluated by the evaluator once per value; a part that reads no row
  (`MAX('Date'[Date])`) once.
- **Errors are values.** A branch not taken drops them, as the evaluator never meets them there. A
  row whose result is one (a Currency divided by zero) leaves the whole to the general path.
- **Sums on every thread.** The values are computed in parallel and added there too, decimal numbers without
  an error but the last rounding (since 2026-12-24, G772; before, one thread added them in the order of the rows): a
  sum of doubles has the bits the evaluation row by row gives. Every cell of a grouping, or of the filters a
  visual's cells differ by, is computed in one pass and kept with the grouped scans. Values of several kinds are
  dealt out by cell, each cell added by one thread, or, where the order does not matter (counts, extremes), each task
  adds its own rows and the tasks' few cells are added together (G734).
- **Few combinations.** A body of few combinations of values (for the cells of a grouping one per 128 rows since 2026-12-24, 2,048 at least; for one cell
  one per 32) is evaluated once for each and weighed by its rows; its values come by
  blocks from 4,096 combinations on. Sums are exact either way, so the choice changes no answer.
- **Which way first** (2026-12-25). An iterator is tried on vectors ([below](#row-expressions-on-vectors-preview_eval_vectorsrs-2026-12-24-g686)),
  then as arrays of numbers, then with tagged values; each gives the whole up to the next. All read the numbers of a column
  from one table (`Flat`, kept with the column and counted with it) or by row (`RealValues`), and those of a related column from one
  for the query. Since sums of doubles are exact on each of them, cost alone chooses.
- **Amounts beside whole numbers** (`IF(c, amount, 0)`) make a decimal number, added in units and divided once on every way, the
  general evaluator's too: as doubles, each amount would be rounded before it is added.
- **Values of one kind** (`preview_eval_blocks_typed.rs`). When every operation gives a decimal number, an amount or a
  truth, whatever the row, a block is an array of machine values: `+`, `-`, `*`, `/`, and since G772 comparisons (but
  `==`), `&&`, `||`, `NOT`, `IF`, `ISBLANK`, `COALESCE` and the conditions of a `FILTER` made of them. A block with a result that is
  not surely so (a whole number a double may not hold) is computed value by value.
- **Whole numbers past 9·10^15** (2026-12-24, G490) are values of the blocks: `+`, `-`, `*` and a sign compute them by the types
  of their sides, the evaluator's own function; they are chosen, compared by `MINX` and `MAXX`, and added in 128
  bits. Any other function that meets one leaves the whole to the general path.
- **Functions over several columns** (2026-12-23, second step): beside `IF`, `SWITCH`, `DIVIDE`,
  `COALESCE`, `ISBLANK`, `AND`, `OR`, `NOT`, `ABS`, `INT`, `SIGN`, `ROUND`, `MIN` and `MAX`, those of
  one value or two that the evaluator itself applies to values: `POWER`, `MOD`, `SQRT`, `EXP`, the
  logarithms, `TRUNC`, `ROUNDUP`, `ROUNDDOWN`, `QUOTIENT`, `CEILING`, `FLOOR`, `MROUND`, `DATEDIFF`,
  `EDATE`, `EOMONTH` and the parts of a date or a time. The evaluator and the blocks call the same
  function.
- **A place among the values** (`preview_eval_blocks_placed.rs`, 2026-12-28, G925; asked by the plan by blocks alone): a median or a percentile of the
  expression in each cell. The values of some rows say between which two numbers it is; one pass counts those before and keeps those between
  ([how](batch-evaluation.md#ranks-of-many-values-medians-of-expressions-deep-pages-2026-12-28)).
- **Texts** (2026-12-23, second step) are chosen (`IF`, `SWITCH`), joined (`&`, `CONCATENATE`) and
  compared, by their place among the program's texts or those a block made. A comparison that reads one column
  is evaluated once per value, by the evaluator: a constant matches a text as its column stores it.
  An iterator counts them, or keeps the first (`MINX`) or the last (`MAXX`) text of each cell, in the
  order of the model's language, the first row's of those that compare equal.
- **A part that reads one column of many values** (`VALUE(LEFT(Entry[Debit] & "", 1))`, 2026-12-24, G643) is evaluated
  once for each too, up to 4,194,304 of them, once the rows asked for are as many as the values; no more than 65,536
  texts are held. Past 4,096 values `&`, `LEFT`, `RIGHT`, `MID`, `LEN`, `UPPER`, `LOWER`, `SEARCH`, `FIND`,
  `CONTAINSSTRING` and `VALUE` run on the worker pool; the evaluator does the values they fail for, and any other
  function. The values of a part are kept for the evaluation: each cell of a visual used to work them out again.
- **The values of the columns read**, one table per column, are shared by the programs of an
  evaluation (up to 8 columns of at most 1,048,576 values): a cell computed on its own (a
  period) no longer reads the dictionaries again.
- **Any list of rows** that an expression reads one by one (`ADDCOLUMNS(Sales, …)`, `CONCATENATEX`)
  has its values by blocks from 4,096 rows on.
- **Not taken**: a boolean as the value, tables and measures in the body, any other function over
  several columns.

Tests (`preview_eval_blocks_tests.rs`): random row expressions, sources and contexts, whose results
must be the same bits as with the path off, and as the evaluator's without the storage engine for
the bodies it adds row after row. Measures:
[benchmarks-log.md](../history/benchmarks-log.md#margins-over-doubles-and-divisions-2026-12-23).

### Row expressions on vectors (`preview_eval_vectors.rs`, 2026-12-24, G686)

The programs above hold a tagged value for each row, looked at again by each operation, and one thread added them
all: about 320 instructions a row for `SUMX(T, IF(T[a] > k, T[b], 0))`. Bodies that read fewer combinations of values were
evaluated once for each combination, one after the other. Now the usual operations have a type before any row is read
and run over plain arrays, inside the grouped scan: about 100 to 150 instructions a row.

- **Types first.** A register is doubles, dates, Currency units, amounts beside whole numbers, or flags, with one byte a
  row for what is blank or failed, and none where nothing can be. Leaves are columns, `RELATED` columns, constants and
  conditions on one column; operations are `+ - * /`, comparisons, `&&`, `||`, `AND`, `OR`, `NOT`, `IF`, `SWITCH`,
  `DIVIDE`, `COALESCE`, `ISBLANK`, `ABS`, variables. Any other operation, or mix of types, leaves the whole expression to
  the blocks.
- **What an array holds is known.** Each column keeps its values as 8 bytes a code with its least and greatest value
  (`Flat`, `preview_store.rs`). The largest magnitude of each result follows: an operation that could pass what a double
  or 64 bits hold exactly is not typed, or looks at its results and gives the expression back. A Currency over
  0 fails the row, which counts only if the branch is taken.
- **Reading.** A column of numbers whose stored ids say its values (`a + b` times the id) is computed from them, with no
  table to look in, once it has more values than the nearest cache holds. Another one with nearly as many values as rows is read
  as one number a row: decimal numbers as sums of doubles read them, whole numbers and amounts as the sums of `ByValue` do, in 32 bits a row or
  fewer (`preview_eval_blocks_held.rs`, 2026-12-27, G913): the least number is taken away and what is left divided by the step they all
  share, so that amounts in cents take a hundredth of the range of their ten-thousandths. They are made by the first question that reads them and kept with the column.
- **Conditions.** A comparison with a constant is answered for the whole column when its least and greatest value agree,
  by code when the column has at most a quarter as many values as rows, else row by row. Where numbers go up with their ids (the two cases
  above but doubles), the constant is looked for among them once, by halves, and each row compares its id with a range of ids: no number is computed (G913). The condition of a
  `FILTER` over more than one value per 16 rows for each thread runs in the same block as the body; where it keeps under a quarter of a
  block, only those rows are computed. A condition on fewer values is judged once for each, as before.
- **Exact sums in any order.** Currency, and whole numbers, are added in 64 bits by the thread that reads the rows, beside
  their sum as a double, which tells the bits above when there may be some; each cell of a small grouping has four
  places taken in turn, since a sum waits for the one before it.
- **Whole numbers past 2^53** (2026-12-28, G946). A product, a sum or a difference of two whole numbers by type, which a double may not hold and 64 bits surely do by the largest value of each column (under 2^62), is computed as whole numbers of 64 bits (`Kd::Long`): what is made of it by `+`, `-`, `*`, `IF` with a blank and
  the aggregation stay so. Beyond, or with decimal numbers, the expression goes back to the program, a value at a time, as before.
- **On this processor's vectors** (G913). Each operation over a block is compiled once for each width of vectors, as the scans are (`scan::wide`). Two things
  kept its loops from being vectors, and are to be watched for: a loop hidden in `extend`, a function of its own that is compiled for the oldest processor; and a value read
  through a reference while bytes are written, which the compiler must read again for each row.
- **Amounts beside whole numbers** are added in units and divided once, as on every way. A cell that turns out to hold whole
  numbers alone is added as such: past 2^53 units a double would round them.
- **Doubles** (`CellSums`, `crates/scan/src/exact.rs`, 2026-12-25). Each value is cut in two whole numbers of 64 bits as it is
  added, 81 bits in all under the largest value the thread has met, so that a cell takes three additions a row; what is left of
  a value far smaller is added alone. A larger value, or 2^21 rows, empties the words in the cells' exact sums. The rows
  of one cell are added in lanes. Before, one thread added each cell in the order of its rows, or tasks of rows
  of a fixed size with compensated sums, so that the last digits were the same on any number of threads.
- **Who adds.** Each thread adds the rows it reads, for every cell, on fewer threads when the sums are large beside the rows.
  Vectors dealt their values out by cell while an order had to be kept: that was slower in every question timed since (1 M and 10 M
  rows, a thousand cells to one a row), and is gone. The arrays of numbers still deal theirs past 1,024 cells, and take the groupings
  of over 2 M cells with under two rows each, where each row waits for a sum no cache holds.
- **Which way.** Sums of exact products keep their own scans (above) when the key of these has at most one group per 8
  rows (4,096 at least), or one a row where vectors do not compute the expression. Combinations of values are still
  evaluated once each where they are few beside the rows, counted in every cell asked. The rules that kept one order of
  addition (a grouping counted for 32 cells however many it had, a list for few rows a cell) went with it.
- **Several members for a row** (`Engine::fanned_totals`, `preview_eval_fan.rs`). Through a many-to-many relationship each
  cell was a pass over the facts. The values are added up once by class of keys that lead to the same members, then each
  class is given to its members, as sums of exact products already were.
  A product is refused by the vectors when it may be past 2^53 and both sides are whole by their values, since whole numbers are then multiplied as such; since 2026-12-29 (G927) not when a side is a column of
  decimal numbers: its type says that the product is one too, however large. Such a product across a many-to-many relationship went row by row, a pair of a row and a member at a time.

Tests (`preview_eval_vectors_tests.rs`): random conditions, branches, divisions and arithmetic against the general evaluator
and against the blocks; the same bits on 1, 2, 3 and 7 threads; values the arrays may not hold.
`preview_eval_fan_tests.rs` asks such iterators through relationships of several kinds.

### Conditions of a `FILTER` (`preview_eval_once.rs`, 2026-12-22, G235)

A running total, `CALCULATE([Sales], FILTER(ALL('Date'), 'Date'[Date] <= MAX('Date'[Date])))`,
evaluated `MAX('Date'[Date])` for every date of every cell, although it has one value per cell.

- **Parts evaluated once.** When a `FILTER` (or a boolean filter of `CALCULATE`) starts, the
  largest parts of its condition that read no row are listed: literals, scalar variables,
  operators and pure functions, aggregations of a model column (`MAX`, `SUM`, `DISTINCTCOUNT`…),
  `SELECTEDVALUE`, `HASONEVALUE`, `ISFILTERED` and the like, `COUNTROWS`, `ISEMPTY` and the
  iterators over model tables, `VALUES`, `DISTINCT`, `ALL` and `FILTER` of them. Their value depends
  only on the filter context the condition runs in, which no row changes (a row context filters
  nothing until a context transition). A part is evaluated when a row first reaches it and kept
  until the filter ends, so a part behind an `&&`, `||` or `IF` no row passes is never evaluated
  and its error stays unseen; a part that fails is not kept. A column of an outer row (`FILTER(ALL(
  'Date'), 'Date'[Date] <= Store[Closed])` inside an iterator over the stores), which the rows
  filtered do not hold, is such a part too (2026-12-23). `EARLIER` and `EARLIEST` outside
  any inner row or filter context are read once before the condition and stand as variables of it
  (`preview_eval_outer.rs`, `bind_outer`, G442), in the expression of an iterator too. A measure,
  another `CALCULATE`, `NOW` and `TODAY` are evaluated for each row, as before.
- **Variables of the condition** (2026-12-23). `VAR d = MAX('Date'[Date]) RETURN 'Date'[Date] <= d`:
  when no variable reads a row, they are evaluated first and the condition is the `RETURN`
  expression, which then takes the paths below. When one fails, the condition is evaluated row by
  row, which reports the error if there is a row. A variable that is a column of the row
  (`VAR d = 'Date'[Date]`), no text, used under operators and pure functions only, is written as
  that column. Beside others that read the row (`VAR y = 'Date'[Year] * 100 + 'Date'[Month]`), those that
  do not are evaluated first, and the condition once per combination of the columns it reads.
- **`CALCULATE(…, ALLSELECTED('Date'))`** (2026-12-23), with `ALL`, `ALLSELECTED` and
  `REMOVEFILTERS` as its only filter arguments, is a part too when they remove every filter a row
  makes. It is evaluated with the context the rows of the `FILTER` give `ALLSELECTED`, in place and in a
  variable alike (`Engine::for_rows`).
- **The paths by distinct value take such conditions**: `FILTER` over a table's rows evaluates the
  condition once per combination of the columns it reads (`filter_by_codes`), and over one
  column's values it is compiled (`preview_eval_pred.rs`), the part's value a constant of both. A
  text column is compared with it, or with a variable's value computed from data (G243), by `=`
  (case ignored), not as a literal is.
- **Comparisons through the dictionary** (`filter_by_order`). Over a table's rows (`ALL('Date')`,
  `ALLSELECTED('Date')`), a condition made of comparisons (`<`, `<=`, `>`, `>=`, `=`, `==`, `<>`) of
  its columns with such values or constants, joined by `&&` and `||`, evaluates no row: each
  comparison keeps a range of the column's sorted values, found by bisection with the evaluator's
  own comparison (texts in the model's order), and the rows are kept by their codes. `ISAFTER` and
  `ISONORAFTER` of the table's columns are such conditions too (2026-12-23): each value of a column is
  placed once beside the one it is compared with, and a row is kept by its codes (`Cond::After`); over one
  column's values they are compiled (`P::After`). The right
  side of `&&` and `||` is looked at only if a row reaches it. A column holding NaN, values of
  several types or a type the value does not compare with takes the paths above, as does a table
  with more than 64 rows per combination of the columns' values, where one evaluation per
  combination costs less than a look at every row.

Measures: [benchmarks-log.md](../history/benchmarks-log.md#margins-and-running-totals-2026-12-22).

### Rows per value (`crates/scan/src/counts.rs`, `preview_eval_found.rs`, 2026-12-24, G490)

A median and a percentile need how many rows hold each value in every group: a total would not
do. So do a sum of doubles too far apart to be added in 128 bits, and a deviation of numbers over 92 bits apart
([Deviations](#deviations-cratesscansrcmomentsrs-2026-12-29-g1122)).

- **Two forms.** A histogram has a place for every (group, value) pair; lists (`scan::value_counts`)
  have the pairs the rows hold. Lists are made when the places do not fit in 4 Mi, or when they are more than
  a cache holds (512 Ki; up to 2 Mi for few rows) and either more than the rows, so mostly empty, or of a column of
  more than 32,768 values, whose rows cannot be counted a few groups at a time (`lists_cost_less`,
  measured by `counts_micro`).
  Both give the values of a group in the order of their codes, so the same bits.
- **Lists** are made by writing each row's place among the pairs to one of 256 parts, ranges of
  places that follow one another whatever the groups: one group of ten million values has as many as a
  million groups of ten. A part is counted in a table when its places are at most 4 a row, else
  sorted.
- **Results kept** (`Found`). The first cell that reads a scan computes the result of every group on
  the scan threads; they stay with the scan, by aggregation. The next cells, a rank over them and the
  query asked again read no value.
- **One scan for all of them.** The scan is kept under one name (`Agg::state`): `MEDIAN`, the
  quartiles and the last decile of a column in one visual read the same one. A deviation reads it where it is kept already.

#### Percentiles (`preview_eval_percentiles.rs`)

`PERCENTILE.INC` and `PERCENTILE.EXC` of a column of numbers, and `PERCENTILEX.INC` and `.EXC` of a
column over its whole table, are one of those aggregations. Until then each cell listed its rows and
sorted their values. The place of a percentile and the number between two rows are computed by the same
functions as in the general evaluator (`Nth`); the two rows around that place are selected, not sorted: each
step keeps the values on one side of a middle one, and adds up the rows of the other. A percentile
written as a number is a grouped scan of the visual; one computed in the cell (a parameter's value)
reads that scan cell by cell. A column that holds a text, a date or a boolean, and any other expression, go to
the general evaluator.

#### Medians and percentiles by group (`crates/scan/src/grouped.rs`, 2026-12-24, G770)

Where the rows of each value would be lists, a median or a percentile of each group alone needs none of them: the
lists sort every row to count its values, and the number at one place of a group needs no order.

- **By group.** One scan puts the numbers of each group side by side (`scan::grouped_values`): the workers write
  each row's group and number to the part its group falls in, then each part is put in order by a count of the rows of its groups.
- **Selected** (`scan::nth`). A sample of about a thousand numbers gives two that the one looked for lies between, but for
  bad luck, in which case all are looked at. The group is read once, those between are kept, and the place is
  selected among them. Nothing is changed, so the median and every percentile of the visual read the same scan.
- **The same numbers.** Currency values are their integers, and doubles are read as integers of the same order. A
  column with a NaN, a negative zero or whole numbers past 2^52 in a selected row goes by the lists, as does a
  cell that adds groups together (a period, a total), a column of several types, a grouping by ranges under a memory
  limit, or one whose lists are kept already for a deviation.

### Running totals in one pass (`preview_eval_sweep.rs`, 2026-12-24, G490)

`CALCULATE([Sales], FILTER(ALLSELECTED('Date'[Date]), 'Date'[Date] <= MAX('Date'[Date])))` by day kept, in
each cell, every day up to its own: the filter, its codes, their groups and the sum were each as long as
the days before it.

- **What it takes**: one argument, `FILTER` over `ALL` or `ALLSELECTED` of a column or of its table (or the
  condition alone), the condition `c <= MAX(c)`, `MAX(c) >= c` or `ISONORAFTER(c, MAX(c), DESC)`, `c`
  one of the grouping's columns, the only one that filters its table, its values positive numbers or
  dates; and a measure of one aggregation.
- **One context.** The days kept depend on the cell only for where they stop, so the evaluator makes the
  filter once, for the last day of the cells. The aggregation is one scan under it by day and by the
  other grouping columns.
- **Carried.** The days are gone through in their order, the total carried from one to the next (`Total`, which
  the sum of any set of groups goes through too): counts, exact sums, ranks, the rows of each value for
  deviations and sums of doubles. Ordered sums of doubles (past 4 Mi places) are carried when the days' codes
  follow the days, so that the additions are the same ones. Medians, percentiles and distinct counts keep
  the way below.
- **Otherwise** (another condition, a measure made of several aggregations, a grouping of many totals of few days)
  the cells are evaluated as before.

### Periods in one pass (`preview_eval_periods.rs`, 2026-12-24, G760)

`TOTALYTD`, `SAMEPERIODLASTYEAR`, `DATEADD`, a moving average or an opening balance gave each cell a filter context of its own: the
list of its days, their filter, the groups of the scan by day they name, then their sum. With as many cells as days,
the time went there and not in reading the rows.

- **What it takes**: a `CALCULATE` with one period among its filters, `TOTALYTD`, `TOTALQTD`, `TOTALMTD`, `OPENINGBALANCE…` and
  `CLOSINGBALANCE…` by month, quarter and year. A period is one of the date functions over a column (`DATESYTD`…, `SAMEPERIODLASTYEAR`,
  `DATEADD`, `PARALLELPERIOD`, `PREVIOUS…`, `NEXT…`, `DATESINPERIOD`, `DATESBETWEEN`, `FIRSTDATE`, `LASTDATE`, `STARTOF…`, `ENDOF…`,
  `FIRSTNONBLANK`, `LASTNONBLANK`) or one over another. The other filters have to be the same for every cell. The measure may be made of
  several aggregations, by operators and `DIVIDE`, and hold periods of its own.
- **Runs of days.** The days each cell sees are read once off the calendar's rows, as runs of places in the order of the days; each
  function gives runs again, by the evaluator's own arithmetic (`moved_dates`, `period_from`, `period_around`).
- **One context.** The filter context is the evaluator's, made for one cell; the cell's own filters and the days' are taken out of it.
- **The days a function reads** are the runs less what the other filters of that context hide of the calendar: a condition on the month set beside a period, or within it, stays a filter of its own, which the
  scan obeys and the next date function has to as well (`shown_days`, G822).
- **One scan** by day and by the other grouping columns, the columns in the grouping's order, so that it is also the one of the
  plain sum by day. By month, it is made first and the plain sum is folded from it (`read_period_first`), the rows of each value too
  (`refold`). Under a slicer that leaves less than a quarter of the days, only the days needed are read.
  When they are days the slicer shows (a year to date under a year, by the key of the calendar), they are read under the slicer's own
  filters, and that scan is the one of the plain sum too.
- **The values.** Counts and exact sums of a run are the difference of two running totals. The rows of each value (sums of
  doubles, deviations) slide: the days that enter and leave are counted. Ordered sums of doubles go on from the last cell when the run
  starts at the same day, and are added again when not, in the evaluator's order. Medians and distinct counts keep
  [the way below](#running-distinct-counts-and-medians-preview_eval_runningrs-2026-12-23-g235).
- **First rows.** Under a `TOPN` ordered by a grouping column first, a `SUMMARIZECOLUMNS` of composed measures computes every
  value and makes the rows of the first groups alone (`first_rows_of`), kept for the next time.
- **Otherwise** (a calendar of the model, week functions, a period inside `KEEPFILTERS`, a date column reached by another grouping table,
  dates before 1900) the cells are evaluated as before.

### Conditions up to a value of the cell (`preview_eval_upto.rs`, 2026-12-25, G804)

`VAR last = MAX('Date'[Date]) RETURN CALCULATE([Sales], FILTER(ALL('Date'), 'Date'[Date] <= last))` by month kept other days in
each cell. The [running totals above](#running-totals-in-one-pass-preview_eval_sweeprs-2026-12-24-g490) take the day as a
grouping column alone, so a filter, its groups and their sum were made for each month, for each measure that names the total.

- **What it takes**: `FILTER` over `ALL` or `ALLSELECTED` of a table or of its columns, or the condition alone, the condition being
  comparisons (`<`, `<=`, `>`, `>=`, `=`, `==`) of the table's columns joined by `&&`: a running total, the last twelve months, a year
  to date or a year before written by hand. The table is one whose rows no other table filters (a dimension at the end of its
  relationships), the values compared are numbers above 0 or dates.
- **The bounds** are any expression that the row does not change: variables, the first, last or only value of a column, operators and pure
  functions. The tree of the cells computes them, once for each different context they can see, variables included.
- **Runs.** In the order of the axis (the one column compared, or the key of the table), a comparison of the axis keeps a run of places,
  found by bisection. One of another column keeps a list of runs, found once for each value of the bound. A cell keeps what
  they have in common, and what `ALLSELECTED` leaves.
- **One context.** The evaluator makes the filter context for one cell, from the same filter with values written out in the place of the
  bounds; the filter it gives is taken out, and the scan is by the axis. The totals are those of the
  [periods](#periods-in-one-pass-preview_eval_periodsrs-2026-12-24-g760).
- **First.** The scan by day is made before the plain sum by month, which is then folded from it, also when the measure divides the
  sum (`SUM(…) / 1000`).
- **Otherwise** (`||`, `NOT`, a condition on a function of the column, a measure as a bound inside the `FILTER`, a filter that
  replaces a column of the same table inside, distinct counts and medians) the cells are evaluated as before.

### Lists in a condition (`preview_eval_inlist.rs`, 2026-12-24, G643)

`FILTER(Entry, VALUE(LEFT(Entry[Debit] & "", 1)) IN D)`, `D` a variable that holds a table, or `Sales[Status] IN {"a", "b"}`
in a `FILTER` over the facts: none of the paths above and below knew a list, so the condition was evaluated in each row.
A list of at most 32 values is now written as `x == a || x == b`, which is what `IN` compares: strictly for the
values of a table, as the column stores its texts for constants. The values of a variable become variables, so that two
cells with other values are not taken for each other. A longer list, one of several columns, an empty one, one of mixed or
computed values stays an `IN`.

### Running distinct counts and medians (`preview_eval_running.rs`, 2026-12-23, G235)

`CALCULATE([Customers], FILTER(ALL('Date'[Date]), 'Date'[Date] <= MAX('Date'[Date])))` by day: one
scan holds the customers of each day, and each cell added the days of its period together, up to
every row of the fact again.

- **The last union is kept** as the number of days that hold each value (for a median, the rows of each
  value), and the next cell changes it by the days that differ: those added, and those left out. A total
  that grows by a day, a rolling month and a year to date read each day once or twice in all.
- **A distinct count** is the values held at least once. **A median** is the value in the middle,
  found through the rows held by blocks of 1,024 values in the order of the values, then computed by
  the evaluator's own median of that value or of the two around the middle: the same number.
- **When it is not worth it** (fewer than half of the days in common), the days are added afresh, as
  before. The unions of four scans are kept, for one evaluation, up to 16,777,216 values of a column.
- **A period that is the rows of the date table** (`FILTER(ALL('Date'), …)`) is read as codes of its
  key for these too, after 16 different ones.
- **Percentiles, deviations and sums of doubles** (2026-12-24, G490) are carried so too, where the pass above
  does not apply (a rolling month): a percentile as a median; the others as the rows of each value,
  added again in the order of the values' codes for each cell. No number is taken away from a total, so
  the bits are those of the days added afresh. A deviation adds the count, the sum and the squares of each day.

### Filters over the fact table (`preview_eval_factrows.rs`, 2026-12-23, G239)

`CALCULATE([Sales], FILTER(Sales, Sales[Amount] > 1000))` filters every column of the expanded
table of `Sales`: the fact to the rows kept, each dimension to the rows those reach. The evaluator
made it so, for each cell: a list of the rows, a mask per table of the expanded table, their
hash, then a scan of the cell's own.

- **The filter keeps what selects the rows** (`FactRows`): the filters the table is seen under
  (none with `ALL`) and one filter per condition `&&` joins, on the columns it reads. An
  aggregation of the fact reads those as if they had been written on the columns (`unfold`): the
  cells differ by a code again and share one grouped scan. What the filter says of the dimensions
  is left out there, since every row kept passes the filter its own row makes.
- **Two filters that different rows may meet stay apart** (`one_conjunction`, 2026-12-25, G767). A sale leads to one product but,
  through a many-to-many or a both-ways relationship, to several teams. `CALCULATE([Sales], Team[Size] > 0, Sales)` in the cell of
  size 0 keeps the sales of a team of size 0 that a larger team shares; read as one context, one team had to have
  both sizes, and the cell was blank. The filters on tables outside the expanded table are read together only when one
  of the sets holds the others, as when the cell's own filters come back with the rows. Else the masks are read.
- **Anything else reads the masks**, made when first asked for and equal to those of the list of
  rows: the values of a dimension, another fact, a filter put or removed over it (`ALL(Product)`
  keeps the rows of the fact), other relationships than those it was made in.
- **Conditions that hold only together** (2026-12-24, G643): `NOT ISBLANK(T[c]) && VALUE(LEFT(T[c], 1)) = 4` is two filters, the
  second of which fails for the blanks the first leaves out. When one fails alone, all are evaluated as one condition.
- **A condition on one column** is evaluated once per distinct value (`RELATED` reads the key), by
  the column's order when it is a comparison, [by blocks](#row-expressions-by-blocks-preview_eval_blocksrs-2026-12-23-g234)
  when the values are many.
- **A condition on several columns** (`||`, arithmetic) is evaluated by blocks of rows into one mask,
  kept for the query. Compared with a value of the filter context (`MAX('Date'[Month])`), it is
  another condition in each cell. When the columns have at most 4,096 combinations of values, each
  cell evaluates those and keeps some, and one scan grouped by the columns as well serves every
  cell (`split_combos`); when they have more, each cell evaluates the rows its other filters leave.
- **A measure in the condition** (`FILTER(Sales, [Amount] > 1000)`) sees the row alone: the context
  transition replaces every filter on the expanded table by the row's values. An aggregation of a
  column of the fact is then the row's own value, and the condition is written so
  (`preview_eval_rowmeasure.rs`) before the rules above. A row other rows are equal to counts as
  many times as there are: these rows are found once, by a hash of every column checked on the
  values, kept with the grouped scans, and evaluated apart. This holds for `SUM`, `AVERAGE`, `MIN`,
  `MAX` and the counts, alone, in a measure or in `CALCULATE` without filter arguments, and for
  operators over them; since the third step for variables, and for an iterator over `Sales` or a
  `FILTER` of it, whose value is that of its body in the row
  (`SUMX(Sales, Sales[Qty] * RELATED(Product[Price]))`).
- **A measure that sees the row through a few columns** (`preview_eval_keyed.rs`, 2026-12-23, third step),
  `CALCULATE([Amount], ALLEXCEPT(Sales, Sales[Customer]))`: the row filters every column of the expanded
  table, each by a mark, and the evaluator's own `CALCULATE` removes some of the marks. With every mark on
  `Sales` left, the row is seen alone, as above. Else the measure has one value per combination of the
  values of the columns left, among those that reach what it reads: a column of `Sales`, several, the key
  or the category of the product. The values are computed together, as the cells of a grouping are
  ([below](#composite-measures-preview_eval_cellsrs-2026-12-22-g238)), in the filters around the row, so
  that the cells of a visual that differ by the filters of `Sales` alone share them; the condition reads
  them by the key of the row.
- **Variables in the condition**: those that read no row are evaluated first; the others are values of
  the blocks. Such a condition, or one that reads values by key, is evaluated by blocks or by the general
  path, never by the evaluator on a row of each combination.
- **`COUNTROWS(FILTER(Sales, …))` and `SUMX(FILTER(Sales, …), …)`** whose condition is any of these
  read `Sales` in the context that keeps the rows, instead of listing them, when the body reads the
  row alone. A condition with a value of the cell, over a cell that shows less than 1/256 of the
  table, still lists its rows: a filter over the whole table would cost more. Fewer than 64 rows
  kept are read one by one, as those of a list are.
- **A value of each cell in the condition** (`preview_eval_cellrows.rs`, 2026-12-23, third step),
  `FILTER(Sales, Sales[Amount] > AVERAGE(Sales[Amount]))` by month, or beside a variable of the
  measure: each cell kept its own rows, with one pass over the table and one scan each. A grouping
  column that filters `Sales` puts each row in one cell, so the values are computed for every cell
  first, as any composite measure is
  ([below](#composite-measures-preview_eval_cellsrs-2026-12-22-g238)), the condition reads that of
  the row's cell by the row's codes, and one pass finds the rows of all the cells, a filter their
  scans share. What is evaluated over the rows must read them alone (aggregations of the columns of
  `Sales`, `SUMX` of a row expression, values made of them): the filter argument also changes what the
  other tables show. A value whose cells cannot be computed together (last year's sales, by day) is
  evaluated in each of them, up to 4,096: little beside a pass over the table for each. From two
  cells on, on tables of 65,536 rows or more.
- **A table variable** (`VAR f = FILTER(Sales, …)`) holds these filters. Used as a filter in the same
  relationship state it places them; its rows are listed when something else reads it.
- **A condition on one column** that compares its value is evaluated once per value of the column
  (`Engine::codes_holding`), plain numbers compared directly; no row is read.
- **A table at the one side of a relationship** (order headers) takes the path from 8,192 rows on,
  unless `ALL` would list its blank row. A smaller one is a set of codes of its key already.
- **Where the general path stays**: a measure of the row beside a value of the cell (once per cell);
  a measure that sees every column of the row but one or two
  (`ALL(Sales[Qty])`), or whose filter arguments read the row or data; one that tells filters apart
  (`ISFILTERED`), changes the relationships or uses `ALLSELECTED`; a key with a blank value in a table
  that has a blank row; a filter that reaches the fact from outside its expanded table when the
  condition sees the row alone; a table that reaches a dimension by two ways; a table under 64 rows;
  an evaluation error, which that path reports or not as before.

Results are those of the general path, sums of doubles in their last digits as the column form's.
Measures: [benchmarks-log.md](../history/benchmarks-log.md#filters-over-the-fact-table-2026-12-23).

### Rows the roles keep (`preview_eval_rls.rs`, 2026-12-24, G484)

Under View as or a server's model roles ([view-snapshot.md](view-snapshot.md#view-as-2026-11-18-row-level-security-still-version-1-every-field-optional))
every evaluation reads the tables with the roles' rows only. The filters were evaluated row by row and the
columns copied one code a row, so tables past 2,000,000 rows were refused. Now:

- **Each condition `&&` joins** in a filter is evaluated once per value of the columns it reads
  (`row_reads`: also inside `LOOKUPVALUE`, `CONTAINS`, `FILTER` over another table, `RELATED`, so
  `USERPRINCIPALNAME()` and a table of rights cost no more), or [by blocks of
  rows](#row-expressions-by-blocks-preview_eval_blocksrs-2026-12-23-g234) past 65,536 combinations. A measure
  that aggregates the filtered table's own columns is read as the row's value, as in [a filter over a fact
  table](#filters-over-the-fact-table-preview_eval_factrowsrs-2026-12-23-g239), unless the model has calculation groups.
  Any other measure, `CALCULATE` and
  `RELATEDTABLE` are left to the general evaluator, a million rows at a time, over the rows the conditions before
  them keep. A condition that fails for a row those leave out fails nothing. 120 s for all.
- **A relationship** carries the rows by codes: which codes the kept rows hold, then one scan of the other side.
- **The rows kept** are one bit each (`bicraft_scan::RowSet`).
- **A column is filtered once for each set of rows, when first read** (`RowSet::segments_of`, `ColData::keep_packed`): its
  segments keep the rows' data ids, runs stay runs, and its values are numbered as the kept rows first meet them.
  Every kernel and fast path then reads it as any other column.

**Why a filtered copy, not one more predicate in each scan.** Everything that reads a column (its
dictionary, its first rows, its order, its counts, `ALL`, `VALUES`) would have to ask the roles, and one that
forgot would show a hidden row. In a copy the hidden rows and their values do not exist. It costs memory for each
set of rows, at most what the same share of the column takes, and one scan per column at the first query; the queries
after it read fewer rows.

Tests: `preview_eval_rls_tests.rs` (the same rows as the filter evaluated in each row, on random models;
nothing of another row left in a column) and `preview_eval_rls_large_tests.rs` (three models, each answer the
one of the model without the hidden rows). Measures: [benchmarks-log.md](../history/benchmarks-log.md).

### Composite measures (`preview_eval_cells.rs`, 2026-12-22, G238)

A plain aggregation over the cells of a grouping has long been one grouped scan read cell by
cell. A measure made of several, `DIVIDE([Sales], [Units])`, `[Sales] - [Cost]`, last year's
sales beside this year's, went cell by cell instead: a filter context per cell, in which each
aggregation found its cached scan again.

- **A tree over the cells.** The measure becomes a small tree whose leaves hold their grouped
  scans, evaluated per cell with the evaluator's own operators, in its order and as lazily: `IF`,
  `SWITCH`, `COALESCE`, `DIVIDE`'s third argument and the right side of `&&` and `||` are made
  into trees only when a cell reaches them, so an error in a branch no cell takes stays unseen.
- **`CALCULATE`** evaluates its filter arguments with the evaluator itself, once per different
  context they can see. The cells that share it are found from the tables the arguments read
  (every table a name, a function or a measure mentions, more rather than less) and the
  relationships that reach them. The contexts differing only by the codes of a few columns, such
  as last year's dates of each month, read one scan grouped by those columns as well.
- **Anything else** (`MAX('Date'[Date])` in a variable, `SELECTEDVALUE`) is evaluated by the
  evaluator once per context it can see, when each is seen by at least two cells on average.
- **`RANKX`** over `ALL(T)` or `ALL(columns)` (2026-12-23): the values ranked among are computed
  once per context the filters on the ranked columns leave (or once per context, when a filter
  argument of the ranked `CALCULATE` reads them), by the evaluator's own `rank_values`,
  and each cell finds its place in them by bisection. Cell by cell, every one of 1,000 products
  looked the same sorted list up under a key as long as the expression.
- **`HASONEVALUE(c)` and `SELECTEDVALUE(c, …)`** of a grouping column (2026-12-23), which guard
  most rankings: each cell has one value of `c`, the answer where the grouped count of the table's
  rows says that a row is visible. The other cells (the blank row, no row) ask the evaluator.
- **The whole measure or nothing.** What the tree does not cover (table functions read by
  every cell, calculation groups, calendars), an evaluation error in any cell, scans past what
  the scan cache holds: the cells are evaluated one by one, which gives the value or the error it
  gave before. Only the time allowed and a cancellation stop the evaluation. Under 64 cells
  nothing changes but for [tables iterated](#tables-iterated-in-the-cells-preview_eval_overrs-2026-12-23-g238),
  nor over DirectQuery tables: the tree may look for filters in a table the
  cells never read, and there each table read is a statement sent to the source.
- **Where it applies.** The columns of `SUMMARIZECOLUMNS` in `dax.evaluate`, and visuals. A visual
  is refused past 20,000 combinations of its grouping columns because each one costs a filter
  context; when every value of the visual can be computed this way, or is a plain aggregation,
  the limit is 5,000,000 combinations, within the same 5 seconds. A visual with one value that
  cannot keeps the limit of 20,000.

Measures: [benchmarks-log.md](../history/benchmarks-log.md#composite-measures-and-detail-tables-2026-12-22).

### Tables iterated in the cells (`preview_eval_over.rs`, 2026-12-23, G238)

`AVERAGEX(VALUES(Store[Name]), [Price])` by product, `[Price]` a ratio, evaluated the ratio in a
filter context per store of every product; `RANKX(ALLSELECTED(Customer[Name]), [Sales])` made the
list it ranks among again for every customer.

- **A row is a cell of a finer grouping.** The context of a row is the cell's, its filters on the
  iterated columns replaced by the row's values. The rows of all the cells are combinations of
  (the cell's codes the expression can see, the row's codes), over which the composite measure is a
  tree like any other, 524,288 rows at a time.
- **The table iterated** is the evaluator's own, evaluated once per context it can see and kept once
  when several give the same rows: `VALUES`, `ALL`, `ALLSELECTED`, `CALCULATETABLE`, a `FILTER`, or
  a model table with a key and no table on its one side. `ALLSELECTED` directly iterated is the
  same in every cell. The condition of a `FILTER` is computed over the rows too when it can be.
- **The values each cell lists** (`VALUES(Sales[Customer])` by month) are read from one distinct count grouped by
  the cells' columns from four contexts on (`Engine::values_by_cell`, 2026-12-24), where each context scanned the
  table once. Bitmaps of more than 64 MiB, and a cell with a blank code (0 in an export's groups), under which the virtual blank row
  shows too, keep the scan of their own.
- **The end is the evaluator's**: `SUMX`, `AVERAGEX`… receive each cell's values in the order of
  its rows, so a sum of doubles has the same bits; `RANKX` receives the values it ranks among.
- **In a row**, a measure, or `CALCULATE` whose filter arguments read no row, turns the row into
  filters; literals, variables, operators and pure functions around them, and the row's own column
  when it is no text, are read as they are. A bare aggregation, a nested iterator that is no
  measure or a filter argument that reads the row leaves the whole to the general path.
- **A column the rows imply** (the customers of a city, by city) is left out of the grouping when
  every row's own value is the cell's, unless a measure names that table: city by customer is more
  groups than a scan holds.
- **Alone** (`ADDCOLUMNS`, `TOPN`'s order keys, `SUMX` in a query): the same, over the rows of one
  table. Up to 4,096 rows its scans are grouped by the filters' columns too, so that the next cell,
  under another filter, finds them.
- **From two cells on**, where the other composite measures wait for 64.
- **`SELECTEDVALUE(Customer[City])` by customer**, a column of the table of grouping columns, is
  read off the visible rows of that table: one value, several, or none. A cell with a blank code
  asks the evaluator, as unmatched facts may add the blank row to it.
- **Not taken**: an expression that names a variable of the cell, `ALLSELECTED` inside the rows of a
  cell in a query (it restores the iteration's own context), columns an iterator added.

Tests: `preview_eval_cells_tests.rs`, and these shapes in the random comparison below.
Measures: [benchmarks-log.md](../history/benchmarks-log.md#tables-iterated-in-the-cells-2026-12-23).

### Members ahead of the cell's (`preview_eval_ahead.rs`, 2026-12-25, G805)

A rank written by hand, `VAR me = [Sales] RETURN COUNTROWS(FILTER(ALL(Product[Name]), [Sales] > me)) + 1`, and the sum of the best,
`SUMX(FILTER(ALL(Product[Name]), [Sales] >= me), [Sales])`, compared each member with the value of each cell: the square of
the members.

- **What it takes**: `COUNTROWS` or `SUMX` of `FILTER` over `ALL` or `ALLSELECTED`, one of whose conditions joined by `&&` compares
  (`<`, `<=`, `>`, `>=`) a value of the member with a variable of the cell. The other conditions choose the members first.
- **One list.** The members and their values are computed once for each different context they can see
  ([above](#tables-iterated-in-the-cells-preview_eval_overrs-2026-12-23-g238)), and sorted by the value compared. The cells, sorted by
  theirs, are gone through beside them.
- **The sum** goes on from one cell to the next. It is exact and rounded once ([Sums of doubles](#sums-of-doubles-cratesscansrcexactrs-realsrs-2026-12-24-g772)),
  so it is the one the evaluator gives in the order of the rows.
- **Otherwise** (numbers past 2^53, texts, a variable used in the value added) every member is compared as before.

`RANKX(FILTER(ALL(…), condition), …)` computes its condition over the members too, where the evaluator asked for it one
member after the other.

### The rows of a table as cells (`preview_eval_rowaxes.rs`, `preview_eval_onerow.rs`, 2026-12-24, G643)

`SUMX(Lot, [Stock] * Lot[Unit Cost])` asks a measure for each row of a table that leads to others (a lot has a
product). The paragraph above took such a table only when it led to none; the others were evaluated row by row, and
each row wrote a flag for every row of the table and of those it leads to: the square of the table.

- **A row as a filter.** The filter a row makes is its number (`FKind::Row`): it keeps the rows equal to it on the
  filter's columns. A `CALCULATE` that takes some of these columns away only shortens the list
  (`ALLEXCEPT(Call, Call[Caller])` leaves the caller), and a scan reads the filter as codes, so that the next row reads the next
  group of the same scan. The row of another table it leads to comes from a list made once for each
  relationship path (`Engine::leads`). The evaluator uses it wherever a row becomes filters, when a column of the
  table, and one of each table it leads to, holds a value of its own for each row; else the flags stay.
- **The rows as cells.** A row is a cell told by the code of its key and by those of the keys of the rows it leads to. The
  latter are left out of a scan where the row implies them (`Engine::lean_level`): movements that know lots alone
  need no product. What a filter argument leaves of the row is looked at on one row and holds for all; when a
  part of the row stays (the caller), its codes are another column of the cells. A blank left alone beside a table's blank row
  goes back to the evaluator, which tells the two apart.
- **What the rows read**: their own columns, `RELATED` ones, `ISEMPTY`, `COUNTROWS` and iterators over `RELATEDTABLE` or
  `CALCULATETABLE` of a table, the variables of the cell (each listed once for each context it can see), columns that
  `ADDCOLUMNS` or `SUMMARIZE` add, and any `FILTER` between them.
  A measure in the rows of a `CALCULATETABLE` is not under its filters: such rows are read so only when the row itself filters
  the columns those filters are on (G794).
- **A variable that holds a table** (`VAR S = FILTER(ADDCOLUMNS(VALUES(Subject), "@a", [Average]), …) RETURN DIVIDE(SUMX(S, …), SUMX(S, …))`)
  is written where it is iterated, when it is read nowhere else.
- **Not taken**: a table with no column of different values, or that leads to one; a `USERELATIONSHIP` in the rows of a table with several
  relationships to the same one; what the paragraph above leaves out.

### The rows of a cell in order (`preview_eval_within.rs`, 2026-12-24, G643)

`CALCULATE(MIN(Stay[Admitted]), ALLEXCEPT(Stay, Stay[Patient]), Stay[Admitted] > Out)`, `Out` a value of the row, has another
filter for every row, and so a scan for each. One scan is now grouped by what else tells the cells apart (the
patient) and by the column compared; the groups of each patient are put in the order of that column, and a cell
finds those between its bounds by bisection. A count or an exact sum is the difference of two running totals, the least and the greatest
of rows up to a bound or from one are known beforehand, anything else folds the groups between the bounds.

- **Taken**: comparisons (`=`, `<`, `<=`, `>`, `>=`, `&&`) of one column of numbers or dates with values of the cell, over one
  aggregation, beside filter arguments that few contexts share.
- **The last value of each**: `MAXX(TOPN(1, Report, Report[Day], DESC), Report[Done])` (and `MINX`, `SUMX`, `AVERAGEX`, `ASC`) is the
  last group of the same list, ties together, a blank before every number as a sort puts it.

### Rows beside a value of their group (`preview_eval_within.rs`, `crates/scan/src/between.rs`, 2026-12-26, G833)

`SUMX(VALUES(Sales[Customer]), VAR m = CALCULATE(AVERAGE(Sales[Amount])) RETURN CALCULATE(SUM(Sales[Amount]),
KEEPFILTERS(Sales[Amount] > m)))` is a cell for each customer. The groups in order of the section above are those of every customer and
amount: about as many as the rows when amounts seldom repeat, too many to be numbered or held on some models. When every cell reads rows of its own, the
values its conditions compare with are now computed first, for all the cells. One pass over the rows then keeps each one that lies within the
limits of its own group (`rows_between`), and the aggregation is a grouped scan of the rows kept.

- **Taken**: the conditions of the section above (`>`, `>=`, `<`, `<=`, `=`, joined by `&&`, on one column of numbers or dates), in
  `KEEPFILTERS` or not; any aggregation of a column the scans have, not sums alone; the value beside which the rows are put is any
  expression of the cell (`AVERAGE`, `MIN`, `MAX`, `MEDIAN`, `ROUND` of one, a variable given around the members).
- **The numbers compared** are those the column's sums keep, one a row, where nearly each row has its own decimal number (`scan::Beside::Rows`), else by code; they are not
  made again for each question (2026-12-27, G913).
- **Many whole numbers, or amounts**, are not made into a table either (2026-12-28, G946): the ids of `ByValue`, or the column's own where they follow its numbers, are turned into the doubles compared a block at a time (`scan::Beside::Even`).
- **Judged and added in one reading** (2026-12-28, G946, `scan::sums_between`): where the cell wants the sum over its members of what each keeps, which member a row is of says nothing more once the row is judged. The sums of whole numbers and amounts
  are then added by cell in the same pass, no mask made and no second scan. The limit of a member that is one aggregation as it is is read out of the scan that made it, no value of the evaluator between them.
- **Left to the groups in order**: two cells that read the same rows with other limits; a column of few values beside the rows (under one
  place of a group and a value for 8 rows), whose groups are few, kept, and serve other conditions.

### Limits on a column of many numbers (`preview_eval_limits.rs`, `scan::Span`, 2026-12-28, G946)

`Sales[Amount] > 10` was asked of every value of the column, made a table of truths, checked for being true everywhere, hashed, turned into bits, and looked up once a row. Of two million values that costs more than reading ten million rows. The rows of such a column
have ids that follow its numbers: its own, or those of `ByValue`. So the condition is asked of some thirty numbers, by halves, until the first id it holds of is known, and the filter is two ends (`FKind::Limits`) with what it says of a blank. The condition itself is asked, not a rule about it: what it rounds or converts is what the ends have.

- **A scan compares the ids** with the ends, a vector at a time (`Selection::spans`), and passes over the segments and zones whose least and greatest id lie outside, as it does for any filter. Two limits on one column are one, and one that every number meets is no filter.
- **Taken**: `<`, `<=`, `>`, `>=` between a column of whole numbers or amounts and a number that is the same for every row, and several of them joined by `&&`, in `FILTER`, as an argument of `CALCULATE`, or in the rows that a one-pass grouping reads.
- **From 131,072 different values on**: the table of truths of fewer stays in a core's cache, and a column of few values is worth grouping by when its limit changes from one cell to the next.
- **Computed from the column** (`Sales[Amount] * 1.2 > 100`): no two ends tell it. A value judged alone costs about what sixteen rows cost by vectors, so a column with more than one value for sixteen rows, from 65,536 rows on, is judged where its rows are, by the program that judges conditions on several columns (`many_for_rows`, `preview_eval_factrows.rs`).
- **Left as codes**: decimal numbers, dates, `=` and `<>`, numbers more than 2^32 steps apart. Who reads the filter by code has its codes, made once.

### Ranks within groups (`preview_eval_arranged.rs`, `preview_eval_among.rs`, 2026-12-26, G833, G846)

`RANK`, `ROWNUMBER`, `INDEX`, `OFFSET` and `WINDOW` sort a relation, then look for the current row in it. The general evaluator does both for
every row, so ranking a table took the square of its rows. The relation is now sorted once (`Arranged`): rows by partition then order, on
the scan pool, each row's place and rank read off in one pass, and an index of the columns that tell the current row.

- **Who shares it** (`Asked`). A variable that holds a table is the same table for every row. `ALL`, `ALLSELECTED` (also when no relation is
  written), `SUMMARIZE`, `CROSSJOIN`, `FILTER` and `ADDCOLUMNS` over them do not read the row's own filters; a measure in `ORDERBY` or in
  such a table reads those that are not on the relation's columns, which its context transition replaces. These filters, the outer ones where
  `ALLSELECTED` reads them, the relationships and the variables' values tell one arrangement from another. A relation this
  does not follow is told by every filter there is; inside a row context it is sorted for each row, as before.
- **Orders** are numbers of 64 bits, with a blank between the negative numbers and zero, or first, or last, as the clause says; texts by their
  place among the different ones. Ties, `SKIP`, `DENSE` and the columns added to tell rows apart are those of the general evaluator.
- **A whole column of ranks** (`ADDCOLUMNS(t, "r", RANK(t, …))`) is read off without looking for any row, and one inside an
  expression (`FILTER(t, RANK(…) <= 3)`, `IF`, `VAR`) becomes a column of the rows first.
- **Ranks written without a window function**, `t` a variable: `RANKX(t, [v])`, `RANKX(FILTER(t, [g] = EARLIER([g])), [v])` and
  `COUNTROWS(FILTER(t, [g] = EARLIER([g]) && [v] > EARLIER([v])))`, with `EARLIER` or with variables that are columns of the row. The
  rows are put by group and in order once and each count is found by bisection.
- **A measure in a visual** (`RANK(DENSE, ALLSELECTED(…), ORDERBY([Sales], DESC), PARTITIONBY(…))`) asks, in each cell, which values
  the filters leave of its columns. The combinations rows show are listed once for the cells that differ by those values alone.

### Members without a row (`preview_eval_absent.rs`, 2026-12-26, G833)

`COUNTROWS(FILTER(Customer, ISBLANK(CALCULATE(COUNTROWS(Sales), 'Date'[Year] = 2024))))` counted the sales of each customer to know whether there
are any. One scan of the sales now marks the keys they hold under the filters that stay whatever the customer, and the condition is
a filter on the key, which the cells of a visual share. The module's notes list the conditions recognised: `ISBLANK`, `= BLANK()`, `ISEMPTY`
of `CALCULATETABLE` or `RELATEDTABLE`, a count of rows beside 0 or 1, and `NOT` of them, over a table told by the key of its relationship or `VALUES` of that key.
The filters of the `CALCULATE` must not depend on the member.

### Values kept together (`preview_eval_together.rs`, 2026-12-24, G491)

A filter table over columns of several tables that is not every combination of their values (`TREATAS({("A", 2024), ("B", 2025)},
Product[Range], 'Date'[Year])`, the rows a measure keeps of a visual) filters each table by its own part, then each
table that leads to several of them by the values together (`FKind::Together`): the sales whose range and year are a row of the
filter. A grouping by these columns lists the combinations kept alone. A table that leads to some of them is filtered by their
part, as a page's selections are (`preview_eval_cross.rs`). What Desktop makes of a table that no fact ties to the
others was not asked.

### What a page's cap counts (2026-12-24, G643)

A visual stops past 400 million rows visited. A row read by a pass over a table's columns, by blocks, counts for an eighth of one
the evaluator visits (`SCANNED_PER_VISIT`): 60 cells that each read 10 million rows were refused before they had taken a second.
The five seconds allowed did not change.

### Groupings where a row counts for several members (`preview_eval_fan.rs`, 2026-12-24, G490)

A grouped scan needs one code per row. A sale of a zone that three sellers cover has three, an answer of a
respondent has one for each of their panels, and a grouping by such a column (through a many-to-many relationship, a
bridge table, or a relationship filtered both ways) was one scan of the facts for each member, by each of the other
columns' combinations when the table had several.

- **What a key leads to.** Filters reach the facts through one relationship at the end, so the code of one column of the
  facts says which members a row is seen under. That is found by following the way the filters go, table after table,
  with the *list* of members of each row where the evaluator has a yes or a no: the same relationships, the same rule for
  blank keys, keys without a row and the virtual blank row. The filters on the tables of the way are applied to the
  rows that carry the members, so a slicer on the bridge drops the members it links by the rows it drops.
- **Classes.** Keys that lead to the same members are one class. The facts are grouped once by class and by the other
  columns, an ordinary cached scan: the totals and coarser levels of a matrix are read from it, since each row
  has one class. Columns read through the same key (the respondent's town) are numbered with it.
- **Members.** Each group counts for each member of its class: sums, counts, averages, least and largest, distinct
  counts, medians and deviations are those of the groups' rows together. The cells share rows, so nothing coarser is
  made from them.
- **Several such columns.** On one way (a seller and their office) they are one member, a pair that some row of the
  bridge holds; on two ways (the panels and the skills of a person) they are independent, as two filters are.
- **Where.** `SUMMARIZECOLUMNS` and visuals, composite measures and the few cells evaluated one by one (once a few
  members were asked for), `RANKX`, iterated tables, sums of exact products (`SUMX(T, T[a] * T[b])`), under roles,
  `CROSSFILTER`, `USERELATIONSHIP` and `TREATAS`. A table lists the combinations its rows lead to instead of crossing its columns.
- **When it does not pay.** Keys that each lead to many members of their own make as many classes as keys. The members
  listed and the groups counted are weighed against the rows that a scan for each member reads, the bridge's
  included; a sixteenth of the keys tells it before the rest is read. Row expressions that are not sums of products,
  percentiles, and a column reached by two ways keep a scan for each member.

Tests: `preview_eval_fan_tests.rs` compares random models (a many-to-many relationship, two bridges on one table, a second
fact filtering both ways; blank, lost and repeated keys; roles) with the general evaluator, each query warm, cold, with
numbered combinations, with lists for bitmaps and without this path. Measures:
[benchmarks-log.md](../history/benchmarks-log.md#groupings-through-many-to-many-relationships-2026-12-24).

### Members counted in the cells (`preview_eval_members.rs`, `preview_eval_spans.rs`, 2026-12-24, G730)

The rows of a table iterated in each cell are listed, then computed: every customer of every month. Three forms of the
measures reports use need no list.

- **An average for each member.** `AVERAGEX(VALUES(Sales[Customer]), [Amount])`, where `[Amount]` is a sum: the
  members' sums add up to the cell's own, and those that are not blank are the members met in the rows with an
  amount. A sum divided by a distinct count, two scans; `SUMX` is the first, `COUNTX` the second. The member may be a
  column of the facts, or the key (or another column of different values) of a table the facts reach, when each
  key of the facts leads to a value of its own.
- **Members that pass a comparison.** `COUNTROWS(FILTER(VALUES(Sales[Customer]), CALCULATE(MIN(Sales[Date]),
  ALL('Date')) >= MIN('Date'[Date])))`, the new customers of a month. One side is the same for a member in every
  cell: it is computed once for each member, as a number. The other is the cell's. Each cell then compares numbers over
  the bitmap (or the list) of its members, that a distinct count of them has anyway. Up to four comparisons joined
  by `&&`, with `<`, `<=`, `>` or `>=`. What a member's side can see of the cell is what the evaluator's own rules say
  (`Engine::touched`), less the filters an `ALL` or a `REMOVEFILTERS` removes.
  A bitmap and a list both tell the members by data id where the column is compressed (`Distinct::ids`,
  `SparseDistinct::ids`): the numbers of the members are then put in the order of the ids. Until 0.15.2 that was done for
  bitmaps alone (G907).
- **A period that moves with the cell.** `CALCULATE([Sales], DATESINPERIOD('Date'[Date], MAX('Date'[Date]), -28, DAY))`,
  `AVERAGEX` of the same dates, `DATESBETWEEN`: one scan by date, whose sorted dates are added up once, and each cell
  reads two places. Under other columns (by product and day) the dates of the period are added one by one. The filters
  the dates replace are those the evaluator itself replaces in the first cell. From 8 cells on. Under `CALCULATE`, not
  where several dates lead to a row (a budget by month, related many-to-many): the evaluator adds it once.
- **Exact numbers only**: Currency and whole numbers whose sum over every row surely fits (64 bits, 2^53). A sum of
  doubles depends on the order of its additions and keeps the list.
- **Not taken**, left to [the lists](#tables-iterated-in-the-cells-preview_eval_overrs-2026-12-23-g238): a member that is also
  a column of the grouping, a filter of several columns on the table of the member, calculation groups, DirectQuery, a
  `CALCULATE` that makes several contexts around them, another expression than a sum.

### Work done once for a page (2026-12-24, G730)

The visuals of a page share their slicers, and the measures of a visual their filters and groups.

- **The rows the filters keep** (`Engine::shared_rows`, `scan::Found`). A scan that filters its rows notes them, a bit
  each, as it goes: a store of 32 words for each block of 2,048 rows. The next scan under the same filters, of the same
  visual or of the next one, reads these bits in place of the filters' columns, whatever it groups by or adds up. A bit
  for each block says that every row was seen: a scan that leaves blocks out has not found them. The last 8 sets of a
  session are kept, with the aggregations (`dax.clear_cache` drops them); where the memory limit leaves less than 16
  times their size, none is. After four sets that nobody asked for again, only filters asked for before are noted: a
  median by day has a filter of its own for each day, which never comes back. When a filter is applied by the grouping
  itself (a year on an axis of months), the scan notes nothing.
- **The columns read there.** Where at most one row in 3 is kept, the codes of each column a scan reads in these rows
  are held beside them (4 bytes a row, 64 MiB for a set), and from the second scan that reads them on, the scans read
  those alone, without a filter: the ten visuals of a page mostly add up the same amounts. Not where the query's memory
  has less than four times their room, nor for a sum of doubles or a median, whose scans are cut by the table's rows.
- **Few rows known.** A measure under `CALCULATE` in a visual of few cells reads a scan grouped by the filters' columns, for the next
  value of the slicer to find it. Where the rows the filters keep are known, and at most one in 8, they are read alone.
- **One state for several aggregations** (`state_of`). A scan by group that gives a sum gives the average, `MIN` gives
  `MAX`, a distinct count the one without the blank, `COUNT` and `COUNTBLANK` each other: they were scanned apart. `COUNTROWS`
  is read from a kept sum of a column without a blank.
- **Subtotals.** The sums of several columns, read in one pass, were scanned again for each level of a matrix. They are
  folded from the finest one, as a single sum was.
- **A rank inside a group.** `RANKX(ALL(Product[Name]), [Sales])` by category and product ranked among one scan for each
  category. A kept scan by several columns of one table now answers a filter on one of them (`refold`): both are read
  through the same column of the facts, so each of its codes tells the kept group and the group asked for. Where the kept
  scan groups by the filter's column and by those asked for, its groups are taken as they are (`slice`), whatever their number.

A condition that one measure adds to the filters goes through `PredSet::narrow`, which lets go of the rows known: without it, a
`FILTER` beside a slicer was lost, or the rows it kept were taken for the slicer's by the next visual (found by the random
comparison before it left the branch).

Tests: `preview_eval_page_tests.rs` (pages of random visuals over the random models of the comparison below, each query by every way
and one after the other), `rows_noted_by_a_scan_filter_the_next_ones` (`crates/scan`).

### Members folded by cell (`preview_eval_percell.rs`, `crates/scan/src/members.rs`, 2026-12-24, G686)

`AVERAGEX(VALUES(Sales[Customer]), [Total])` by day needs the total of each customer of each day, then their
average. Iterated tables ("Tables iterated in the cells") list the customers of each day first, by a scan for each day when no bitmap of them fits, then reads
their totals from a scan grouped by both. That second scan is the list: a customer without a total counts for nothing
in `AVERAGEX`, `SUMX`, `MINX`, `MAXX` and `COUNTX`, and one with a total has rows in the day, so the day lists it.

- **One scan, folded.** The groups by (cell, member) are read in order and each adds its value to its cell: from a scan
  already kept, or from a dense one when the pairs are at most a quarter of the rows.
- **The groups are not held** when most pairs would be empty (400 days by 100,000 customers for 10 M rows). `Members` routes the rows to
  parts by a hash of the pair that can be undone, so 8 bytes a row are enough; each part adds its rows in a table that
  stays in a core's cache and gives each pair to its cell. A fixed run of parts has a state for every cell, whatever the threads, and reads
  its rows in their order: sums of doubles have the same bits on 1 thread and on 4.
- **Members with a row each** (an identifier of the facts, `Alone` in `members.rs`, 2026-12-26): each row is a member, so its value goes to its cell
  as it is read. Nothing is routed, listed or held but the cells' states.
- **Taken**: the values of a column (`VALUES`, `DISTINCT` of the facts' own), of several (`SUMMARIZE` of the facts,
  `CROSSJOIN` of `VALUES`), one aggregation of one column, conditions that compare it with a value the same in every cell
  (`COUNTROWS(FILTER(VALUES(…), [Total] > 100))`), up to three such iterators in one another. A subtotal is a coarser cell: its members are
  folded again, since its average is not that of its cells.
- **Left to the lists**: a condition a blank passes under `COUNTROWS` (only the list tells the members without a total),
  a filter on the member's column together with others, relationships changed by the context, the contexts of a `CALCULATE`, a measure made of several
  aggregations. Whole numbers whose sum may pass 9 × 10^15 go there too; decimal ones, whose sum is exact and rounded once, do not.
- **Kept**: the folds of up to 4,096 cells, 32 of them, with the other results.
- **The rows of a table as cells** (above) are cells here too, those they lead to left out where the row implies them.
- **`CONCATENATEX`** of a table in each cell takes the loop of iterated tables, conditions and added columns included, its texts and its
  order computed for the rows of every cell at once. The rows' own texts are read by their codes where they are shown only, never
  in a condition. The members of each cell are listed from one scan also when a bitmap for each cell would not fit.

Tests: `preview_eval_percell_tests.rs` (the shapes and their near misses, on random models), `crates/scan/src/members_tests.rs`
(against naive loops), and these shapes in the random comparison below.

### Measures nested deep (`preview_eval_stack.rs`, `preview_eval_shared.rs`, 2026-12-24, G541)

The evaluator calls itself for each level of an expression and for each measure it reads.

- **Stack.** A command or a page starts with 4 MiB of stack at least. Where less than 1 MiB is left (G1194), the next level
  runs in another part of 16 MiB, given back when it returns; an evaluation takes 16 parts at most, counted in its
  memory. 4,096 measures may nest; past either limit the measure is refused.
- **Let go of.** Frames of the plan by blocks hold one another, by the rows they come from and by each kind of filter: they are let
  go of where there is room (`Drop for Frame`, G1088, G1136). The parser takes a quarter to half a megabyte for the deepest
  expression it reads: twice that is left at the end of a part. An expression computed whole looks at each of its levels.
- **Values kept.** In one filter context a measure is evaluated once. `CALCULATE`, an iterator and a calculation
  item make a context at each reference, so from four measures down a value is also kept by what its context
  holds: the fingerprints of its filters (one there twice counts once), the relationships it changes, the
  calculation groups applied, the grouping columns, and the filters `ALLSELECTED` restores when the measure
  reads them. Not kept: a value a random number made, one that depends on the subtotal or the measure selected
  around it, an error, and a measure that reads no other (its scans are kept).
- **Cycles.** Measures that read one another in a circle are refused with their path.
- **Looking without evaluating.** What asks something of a measure's expression before evaluating it (which tables it
  reads, whether it is blank without rows) follows each measure once for one question, not once per path to it
  (`Engine::empty_measure`, G672).

### First rows of a large table (2026-12-22, G238)

A table, a multi-row card or a one-field slicer with more groups than the evaluators hold
(2,000,000 without a memory limit) used to be refused on the canvas while its export wrote its
first rows. The canvas now takes the export's path (`first_rows` in `preview.rs`, over
`Eval::top_rows`, `first_groups` and `best_rows`): the grouping columns' values are ranked in the
visual's order, and only the first groups are kept while the rows stream by.

- The rows, their order, the total row and `visual.rows`' windows are those the export writes.
  Windows are cut from the first 100,000 rows, kept as any table's result is; one past them is
  evaluated on its own, up to row 1,000,000. Its scroll range ends there, and it says so
  ([render.md](render.md#results-past-a-million-rows-2026-12-23-g165-35)).
- The places of a column's values in their order (its sort ranks) are kept with the column, as
  `MIN`, `MAX` and `TOPN` keep them, so only the first read ranks 2,000,000 names. They are
  computed on the scan pool; a column with a sort-by column is ranked at each read.
- `total_rows` is the number of rows when it is known: always when the table is sorted by a
  value, up to 2,000,000 rows when it holds grouping columns only. Otherwise it is null and
  `total_rows_over` says how many rows there are more than; the scroll bar then spans those.
- A table of grouping columns only is read this way whatever its size: the same rows and count,
  without a row per group.
- A visual past 20,000 combinations whose values do not depend on the order of the rows (counts, distinct
  counts, `MIN`, `MAX`, sums of Currency or whole numbers) is computed over all of them first, by one
  grouped scan per value (`exact_values`, 2026-12-23); the row-by-row evaluator comes second for it.
- What reads every row keeps the refusal: measure filters, conditional formatting of cells, "Show
  value as", visual calculations, items with no data. So do measures only the general evaluator
  computes, and an order in which two values of a grouping column sort as equal (it depends on
  every row), unless the table's values aggregate one table. Sorted by a value, every group is
  made before the first rows are known: up to 8,000,000 groups, refused past them as its export is.
- Under a memory limit the rows wanted are counted against it first (512 bytes each).

Measures: [benchmarks-log.md](../history/benchmarks-log.md#composite-measures-and-detail-tables-2026-12-22).

### First rows of many groups (`preview_eval_topn_narrow.rs`, 2026-12-24, G722)

A visual asks for the first 502 rows of a grouping ordered by its own columns (`TOPN(502, SUMMARIZECOLUMNS(…),
Customer[Name], ASC, Product[Name], ASC)`). Every group was listed, its value built, and its names compared: a
million of them for 502 rows.

- **The first values of the first key.** The rows of the facts (of a sum or an average, the values that are
  not blank) are counted by that column alone, and its first values that hold some, in the column's order, become a filter: the grouping reads the rows of those only. An item
  that is blank where no row is (a sum, an average, a count, a ratio or a `CALCULATE` of them) shows no other group;
  any other item goes the long way (`Engine::reads_its_rows`). How many values are enough is a
  guess: the rows a value holds, drawn among the combinations the filters leave of the other keys, for eight times the groups
  wanted. The groups found are counted: with fewer than asked it is done again with as many values as the first ones make
  likely, then with all of them. It is tried from
  131,072 possible groups on, at least one for every 32 rows, when the column has four times the values needed.
- **Key after key** (`first_by_groups`). The groups before the last value kept of a key are settled; only those that
  tie on it are ordered by the next key. A first key of three values left a third of the groups to be sorted by name.
- **Subtotals, level by level**: see `Engine::first_of_levels` (`preview_eval_subtotals.rs`); each level asks for its first
  rows as above.
- **Beside `preview_eval_leading.rs`** ([above](#the-first-rows-of-many-groups-preview_eval_leadingrs-2026-12-24-g686)), which is
  tried first: this one takes what it leaves, measures with `CALCULATE` above all.
- **The last selection compares numbers**, not texts ([Sorting many rows](#big-dimensions-skewed-data-and-per-query-costs-preview_eval_predrs-2026-10-26)).

An error in a group that is not among the rows read (a sum past its type) is not met, as in the combinations no row
holds. Tests: `the_first_rows_of_many_groups_are_those_of_all_of_them` (random models and queries against the
general evaluator, both paths counted; `BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED`).

### Windows of a large result (`preview_columns.rs`, 2026-12-23, G247)

`visual.rows` evaluates a table's, a multi-row card's or a one-field slicer's whole result once and
cuts every window from it. That result was written in full before the first window: a row of values
per group, sorted, turned into JSON, then packed.

- **The result is kept as columns**: each grouping column's codes (the values stay in the model's
  dictionary), each value as a number, and the order of the rows. The order is made from one number
  per row, the ranks of its codes and the bits of its value, instead of from texts. A window writes its own
  rows, a search each row's first value.
- **Both evaluators give it**, and the column-only reader (`Eval::all_rows`), which a one-field
  slicer takes: the ranks of the visible codes, sorted, each once.
- **What the rows were still written for keeps them**: a value that is a text or a date, an order by
  two values or with a value that is not a number (NaN), a measure filter, conditional formatting of
  cells, "Show value as", visual calculations, sparklines, items with no data, the groups a
  DirectQuery source sends.

Measures: [ui-perf.md](ui-perf.md#the-first-window-of-a-large-result-after-g247-2026-12-23).


**A window past the rows kept whole** (`preview_window_rows.rs`, 2026-12-28, G850). A table visual of columns alone with more than 5,000,000 rows keeps none of them past row 100,000. A row is a key, the ranks of its
values in the visual's order, and the visual lists each different key once. The keys of some rows taken all over the table cut the order in parts (1,024 at most); the different keys of each part are counted once, a few
million rows at a time, and the counts kept for the next windows of the same visual, data and filters. A window is in one part or two: one pass over the rows on every core keeps the keys of these, which are put in order. So the
depth costs nothing, there is no last row, and the number of rows is told exactly. Where the order is not one of the values alone (two that sort as equal), the rows are read up to the last one written, as before.

### Whole numbers (`preview_whole.rs`, 2026-12-23, G286)

A whole-number column holds 64 bits; a double holds every whole number to 2^53 only. The evaluator held
all numbers as doubles, so identifiers of 17 to 19 digits that share one were one value: two products
had one total. A value is now one of two:

- `V::Whole(i64)`, a whole number of 9·10^15 or more, plus or minus. Keys, comparisons, sorts, sums and
  texts read its 64 bits.
- `V::Num(f64)`, a decimal number, or a whole one below 9·10^15, which a double holds and shows exactly.

**Why not a whole-number case for every whole number.** `V::Num` is matched in about 150 places. With
that case, one of them forgotten changes the answer of every report; with this one, only that of numbers that
were wrong before. Ordinary numbers keep their code and their speed. The price: a small number without
a fraction may be whole or decimal, and its value does not say which.

**Where it matters, the type tells** (`Engine::is_whole`, from `static_type`): only when a result
passes 9·10^15 or an operand is a `V::Whole`. The rules are those of the implicit conversions of the
operators ([Data types in Power BI](https://learn.microsoft.com/power-bi/connect-data/desktop-data-types)):

| Operation | Whole and whole | Whole and decimal |
|---|---|---|
| `+`, `-`, `*` | whole, exact | decimal: both as doubles |
| `/`, `DIVIDE` | decimal | decimal |
| `SUM`, `SUMX` | whole, added in 128 bits | decimal |
| `AVERAGE`, `AVERAGEX` | the exact sum, divided as doubles | decimal |
| `=`, `<`… | digit by digit | as doubles |

- `MEDIAN` of whole numbers is one of them, or a decimal number between two
  ([CONVERT](https://learn.microsoft.com/dax/convert-function-dax) says so of `MEDIAN`).
- A variable has the type of its definition (2026-12-24, `preview_eval_vartypes.rs`). A reference may be evaluated far
  from where the variable is bound (by cells, by blocks, in a condition written again), so its name leads to
  the definition: when an expression is parsed, each scalar variable is renamed to its name and a mark of its
  definition, under which the engine keeps it. The same definition always gets the same mark, so what is cached
  by an expression's text stays so, and nothing is typed before a result passes 9·10^15.
  The names the evaluator itself puts in the place of a part of an expression (the value of an `EARLIER`, read once for
  every row; an argument computed cell by cell) lead to that part the same way (G596).
- A type that is not known (an `IF` of two types) counts as whole beside a `V::Whole`, else as
  decimal, which is what the evaluator did.
- **Kept as they were, the documentation being silent:** a whole result past 64 bits is the nearest double;
  a whole number is compared with a decimal one as doubles. Both wait for the reference engine
  ([G286](../gaps-open.md#g286-whole-numbers-past-253-are-doubles-in-queries-2026-12-23)).

**The other paths.** The storage engine already added whole numbers in 128 bits, when the total was sure to fit
a double: it now takes every whole-number column (`Engine::whole_codes`), and rounds nothing. The
row-by-row evaluator (`Ir`, `ColView::wholes`) and the rows kept as columns (`Numbers::wholes`) carry them too.
Row expressions by blocks (`preview_eval_blocks.rs`) hold them too since 2026-12-24, but for the functions other than
`+`, `-`, `*`, a sign and a choice, which leave the expression to the general path.
A computed column of whole numbers holds them all as such (`whole::one_kind`), so that it is added as one.

Tests: `preview_eval_whole_tests.rs`, and the random comparison below, whose identifiers are neighbours and
whose quantities pass 2^53 in some models.

**Speed** (measured on 2026-12-23, Linux, 4 threads, a release build without link-time optimisation; the build before
and this one run by turns, the best time of each):

| Bench | Before → after |
|---|---|
| `storage_micro`, 1 M sales, 37 queries, cold | 0.98 times the time (geometric mean) |
| the same, warm | 1.00 |
| the general evaluator alone, 20,000 sales, 10 queries | 1.04; E01 1.10 |
| `variant_micro` (big dimension), 200,000 sales, 14 queries, cold; warm | 1.00; 0.97 |
| `whole_micro`, 1 M sales of 19-digit identifiers, 9 queries, cold | 0.79: a sum by name 4.16 → 1.82 ms, ranks 4.49 → 2.03 ms |

Two lines are slower by the clock and not by the work. `COUNTROWS(FILTER(Ventes, …))` (E10) takes 4 to 12 % more, and
the general evaluator about 4 %; counted by callgrind over the same runs, E10, E01 and Q04 execute 0.2 to
0.5 % fewer instructions than before, none of the filter's functions more. To measure again on the release
profile. One step does more: ranking the values of a column compares a key 8 bytes longer (about 7 % more
instructions in the comparisons, once per column).

### Every fast path against the general evaluator (`preview_eval_same_tests.rs`, 2026-12-23, G285)

Beside the differential tests of each path, one test draws the data that breaks assumptions (a snowflake,
an inactive and a one-to-one relationship, sometimes many-to-many ones, calculation groups and roles, a second
fact, unmatched, blank and 19-digit keys, texts
equal but for case or trailing spaces, dates before 1900, Currency at its limits, empty tables) and
queries of the shapes above and of their near misses. Each query is answered without the storage engine
(the reference), with it cold and warm, with the filters over a fact table, the composite measures and
the grouped iterators turned off one at a time, from the same model saved and opened again (whole and
by ranges), and with the report's aggregations; the rows of a table, a slicer, a matrix (with its subtotals) or a chart are
made written, as columns, as first rows alone and by the row-by-row evaluator; a continuous axis' points come from the
codes, from the evaluated rows and from every row written. With roles, the same session answers with and without
them. Values, row order and errors must agree. The numbers drawn add up
exactly in any order, so that a difference is never rounding. A failure prints the seed, the
query shrunk while it still differs, and the data rows that matter. A way added to the evaluator that walks
expressions has to look into every form (`inside`, `preview_eval_once.rs`): the queries drawn hold sums of more operands than a
tree has levels, which are one flat node. No time limit stops these comparisons (`without_time_budget`), only
the count of rows visited: a loaded machine gives the same answers. An average of equal decimal numbers is
that number on every path of `AVERAGEX` (`Bounds`), since a last bit decides a tie.

What a query keeps for the next is compared too (`preview_eval_sequence_tests.rs`, 2026-12-24, G731): the queries of a model are
asked one after the other, nothing forgotten, forwards then backwards, the roles changing between them, against each asked
alone. A key must say all that its result depends on. A grouping is filed under the columns whose codes it groups by:
months read through the dates of the sales are not the dates.

The same models in a database, read by DirectQuery, answer as their rows imported do
([model-objects.md](../formats/model-objects.md#the-same-rows-imported-g285-2026-12-24), 2026-12-24).

The same models with user-defined aggregation tables built from their sales
(`user_defined_aggregations_answer_as_the_detail_table`, G190) answer queries and visuals as without
them ([model-objects.md](../formats/model-objects.md#aggregation-hits-2026-12-20)).

## Caches between queries

The grouped scans (aggregation, column, base filters by content, relationship overrides,
grouping columns), the lookup tables of many-to-one paths and the `ALL` tables only depend on the
model and its data: the session keeps them from one evaluation to the next (`dax.evaluate`, the
viewer's visuals), as Analysis Services' storage engine keeps its cache, keyed by the model's
hash and the data's generation. A query that defines its own columns (`DEFINE COLUMN`) does not
share its results.

Results kept **by expression text** (iterators such as `SUMX`, `SUMMARIZECOLUMNS` tables of pure
expressions, counted groupings, the values `RANKX` ranks among) carry in their key a fingerprint
of every measure of the evaluation (a query may redefine one), the filter context by content and
the relationship overrides, and are kept only when the expression and the measures it uses are
**pure**: no clock (`TODAY`, `NOW`…), no random value, no user, no `ALLSELECTED`, no calculation
item function. An impure expression is recomputed at each query.

**What an expression reads around it** is in the key too since 2026-12-25 (`Engine::around_text`, G767): the columns grouped
by when it, or a measure it reads, asks for them (`ISINSCOPE`), the filters `ALLSELECTED` restores when it reads them, by name or as the
rows a window function moves among, the subtotal being made, and the calculation groups already applied. Before,
`RANKX` among values that ask for their grouping ranked among those of the query before, and
`FILTER(Sales, Sales[Qty] * [Measure] > 0)` kept the rows of another grouping of the same query.

#### What each kept result depends on (2026-12-25, G767)

Read off the code, each key against what makes the value. "Filters" are by content, those that the result is under;
"relationships" are what the context changes of them. All go with the model and the data (`Store::key`), and each set
of roles has a store of its own.

| Kept (`Store`) | Its key | What it depends on besides, and why the key may leave it out |
|---|---|---|
| Grouped scans (`entries`; those not surely exact: `refused`) | aggregation, column, grouping columns in order, filters, relationships, the codes asked for (`Wanted`), terms or the text of a row expression with its constants and what it reads around it | a scan whose groups share rows is marked (`SHARED_ROWS`, with the columns that share them), so no total is read from it |
| Combinations numbered (`numbered`) | table, grouping columns and how each is read, filters, relationships | |
| Combinations listed (`listed`) | how they were made and from which tables, whether a hidden blank row is listed, columns, filters, relationships | |
| Ways to several members (`fans`), their cells (`spreads`) | table, columns, filters, relationships; the numbers they are of, held | |
| Lookup tables (`luts`), tables reached (`reach`) | table, column, relationships | filters change neither |
| Columns numbered together (`fusions`) | table, columns, relationships, the column they are read through | not made for codes asked for |
| Conditions on a column (`conditions`) | column, the filters that reach its table, relationships, the blank rows listed, the condition compiled | one that reads a row or the context is not kept |
| Distinct values (`values`, `by_group`) | column (and the grouping one, the codes asked for), filters, relationships, with the blank row or not | nothing is kept for a table whose blank row is hidden |
| `ALL` of columns (`all`) | columns | the same |
| Iterators and counts (`iters`), values ranked among (`ranks`), tables (`tables`) | text, measures, hidden blank rows, what is read around, filters, relationships | not kept with a variable in scope; `ranks` leaves out the filters on the ranked columns, which each row replaces, unless a filter argument reads them |
| Iterators shared by contexts (`iterated`) | the same text, the filters shared, the columns the contexts differ by | not made under changed relationships, calculation groups or codes asked for |
| Equal rows (`equal`) | table | |

`alone` and `fans.apart` hold choices, not values. For one evaluation: the values by row of an iteration (`each`: its rows by
address, held), the filters over a fact table (`Facts`: text with the variables' values, what is read around, relationships; a value of
the filter context keeps a condition out), and the measures nested deep (`Met`).

**A scan to fold is looked for among those that may serve** (`preview_eval_entries.rs`, G766): the scans that have groups are
filed by aggregation, column, relationships and terms, then by their filters. A context looks at those of its own
filters, and at those of some of them, each choice of its filters looked up while the choices are fewer than what is kept. It looked at
every scan kept, so that iterators in one another took a time that grew with the square of their contexts.

`dax.clear_cache` empties every one of these caches (not the relationship indexes below) and the per-column tables of the rows (see
"Data"), keeping the data open, its columns read and their dictionary tables: the next query runs
as Analysis Services does after `ClearCache` (what the bench calls *cold*).

### Sums by date hold the sums by month (`preview_eval_refold.rs`, 2026-12-23)

A running total or last year's value reads its sum grouped by date; the same sum shown beside it by
month, in one year, was a second scan of the facts. A kept scan now answers another grouping or
filter that reads the fact table through the same columns: by month in 2024 from by date, by
category from by product.

- **When.** Each group of the kept scan must fall whole into one group asked for and on one side
  of each filter it does not have. That is checked over every code of the fact's column (the
  foreign key), so nothing is assumed about the dimension: two dates of one kept group in two
  months, or a kept month half in the filter, and the table is scanned. The kept scan must have
  at most one group per two rows of the table, and the foreign keys it groups through at most one
  value per two rows; up to four are tried, the smallest first.
- **What.** Exact states only: rows, blanks, Currency and whole-number sums, first and last
  values. A sum of doubles depends on the order of its additions, and distinct counts keep their
  own scans.
- **The order.** The scan by date has to come first. Where a table or a visual reads an aggregation
  both as it is and shifted in time (`TOTALYTD`, `CALCULATE` with a time intelligence function, in
  one measure or in two), the shifted one is evaluated in the first cell before the rest
  (`Engine::read_dates_first`).

Tests (`preview_eval_refold_tests.rs`): random star models with blank and unknown keys, a kept
grouping then coarser ones under filters, against the evaluator without the storage engine, the
folds counted.

### A slicer clicked again (`Engine::by_choices`, 2026-12-31, G960, G810)

A choice of a slicer was a filter of the scan, so each further choice read the rows again.

- **When.** A question filters a column otherwise than the question before did (`Choices`): the slicer was clicked. The
  different filters of one question, those of its measures, are no click.
- **What.** The scan is then made once by the columns of the slicers that were clicked beside those asked for, under the
  filters that did not change, and kept. This choice and the next ones are cut from it by the fold above.
- **Not taken**: more than one group per 16 rows, less memory to spare than twice the groups take, distinct counts, sums
  of doubles, and the first and last values of a column whose values are not in order yet.
- **The fold asks the groups, not the members.** Where what is asked of a column is told by the very column that the kept
  scan groups by, its groups are matched, not each of the keys that lead to them. A slicer of some segments of 600,000 customers: 3.1 to
  4.3 ms a click before the change, 0.1 to 0.3 with it.
- **Measured** (`crates/engine/examples/slicer_bench.rs`, 3 M synthetic rows, 4 threads, release without link-time
  optimisation; the median of the clicks after the sixth, the program before the change and with it by turns, three times): a page of
  six visuals 15.6 to 16.9 ms, then 7.2 to 8.0; one card 2.0 to 2.3, then 0.1 to 0.2; columns by region 2.2 to 2.9, then
  0.1 to 0.2; last year's line 2.8 to 3.2, then 1.2 to 1.5. The first clicks take as long as before. A distinct count and
  a table by a slicer's own column still read the rows, 2.5 to 3.2 ms each.

Test: `a_slicers_next_choices_read_no_row`, random models and choices beside the evaluator.

### Distinct counts and several sums under a slicer clicked again (2027-01-02, G960)

`Engine::by_choices` left three things to read the rows at each click.

- **Several sums of one visual** are read in one scan (`prefetch_sums_scan`), which did not know of the slicers. It was the cause looked for
  when a visual by a slicer's own column was seen reading the rows. It now goes by the same columns (`choices_of`).
- **Distinct counts.** The scan by the slicers' columns holds the values of each group as a bitmap or a list, and a click puts
  some of them together, those of the other choices left out (`scan::NO_GROUP`). Not where they would take more than 8 bytes a row
  (`BYTES_A_ROW`) or 64 MB: the first click would take seven times one scan. Nor where one of the slicers clicked does
  not fit: each of its clicks would make the scan again. Lists put together are marked in a bitmap, not sorted.
- **`COUNTBLANK`**, which has the state of a count.

Measured (`slicer_bench`, 3 M synthetic rows of three shapes, `even`, `ordered` and `wide`; release without link-time optimisation;
medians of three runs, the program before the change and with it by turns; milliseconds of a click after the sixth):

| | 4 threads, before | now | 1 thread, before | now |
|---|---|---|---|---|
| The page of six visuals | 4.6, 2.0, 3.5 | 1.2, 1.4, 1.3 | 9.5, 2.8, 5.2 | 1.2, 1.3, 1.2 |
| A card of distinct customers | 1.99, 0.74, 2.45 | 0.10, 0.08, 0.17 | 3.91, 1.57, 4.18 | 0.09, 0.07, 0.13 |
| Customers by category, a slicer's column | 2.29, 1.38, 3.35 | 0.36, 0.15, 0.50 | 4.62, 1.85, 5.80 | 0.31, 0.13, 0.49 |
| Customers under segments of customers | 3.07, 1.21, 5.90 | 0.44, 0.10, 0.80 | 9.14, 3.32, 16.48 | 0.45, 0.10, 0.83 |
| Distinct products by month | 1.60, 0.73, 1.35 | 0.22, 0.21, 0.21 | 3.81, 1.70, 3.78 | 0.18, 0.17, 0.18 |
| Customers by region | 2.13, 1.78, 2.31 | 2.47, 0.32, 2.64 | 4.71, 2.40, 4.75 | 4.85, 0.41, 4.77 |

The last line is the case left out for two of the shapes. The clicks that make the scan: 10 to 15 ms for a card of customers, once for each slicer, where one scan takes 2 to 4.
180 drawn questions over six models of 1 M rows (seed 874814, drawn after the build), 1 and 4 threads: level, 0.98 of the time before.

Tests: `every_kind_of_value_follows_a_slicer_without_the_rows`, `groups_left_out_add_nothing_to_a_union`.

### Rows looked for among those known (`PredSet::among_known`, 2026-12-31, G824)

The rows that the slicers of a page keep are known (above, "Work done once for a page"). A condition of a measure beside
them is another set of filters, whose rows were looked for in the whole table. Where some of the filters are known to
keep one row in 32 or fewer, those that all of them keep are looked for among these. Not with a range on a column of
many numbers. Test: `a_condition_beside_slicers_reads_the_rows_they_keep`.

### Answers kept over a save (2026-12-31, G1178)

A save that writes the rows the open file had, under the names it had, changes no figure: `before_save` notes under
which version of the data and the model the visuals' answers are kept, and `after_save` says that the version just
written is the same (`Answers::version_of`). Not where a table or a calculated column is computed in the session, nor
for a project. Test: `a_save_keeps_the_answers_of_the_visuals`.

### Calculated columns no save has written (2026-12-31, G1124)

They were computed again after any edit of the model. Each now has a print of what it reads (`crate::recalc::prints`:
its text, the measures, columns, tables and relationships on the way), and stays while its print does; so do
calculated tables. A model of more than 256 of them keeps the former rule. Test:
`an_edit_computes_again_what_reads_it_alone`.

### One scan for what a visual shows together (2026-12-25, G824)

Each of these read the facts twice, or once by more groups than anything asked for.

- **A period beside its plain sum, under a filter of the measure's own** (`Engine::kept_finer`). The scan by day under
  `Element = "PRCP"` was made first, then the sum by month asked for a scan by month and by element, which it could serve no better.
  A kept scan under the same filters, through the same columns, is now looked for before a filter becomes a grouping.
- **A period under a slicer of dates** (`Engine::slicer_spares`). Two scans under the slicer were preferred to one of every day as soon as the slicer
  left fewer than a quarter of the days. It is now asked what the slicer spares: the statistics of the segments say how many
  rows each scan would read (`Selection::rows_read`), and two scans are made when they read less than one. Facts that do not
  follow the days are read once. A year to date alone still reads the slicer's days, which hold those it adds; beside last year's, both come from the scan of every day.
- **The same period in every cell** (`Engine::one_period`): last year's rows by orbit, under a slicer of a year. The days are one filter when a scan by
  day and by the others would make more than 262,144 groups.
- **A filter made a grouping for the period of a cell** (`Engine::keep_as_filters`), where the scan under that filter is kept already. And the scan by all the
  values of a filtered column (`preview_eval_families.rs`) waits for a fourth value where its groups are more than 131,072: it sorts the rows by
  group, which took as long as three scans of one value each.
- **One filter in the whole visual** (`Reads::one_filter`). Below 64 cells every filter on a column became a grouping, for the measures under other
  filters. A visual whose measures all read a column under the same filters reads the rows these keep. Rows counted under a filter of a dimension do so only where
  the facts follow the cells, in runs (`Engine::rows_counted_alone`): elsewhere the grouping costs a fifth less.
- **Rows counted beside a sum** (`Engine::items_first`): the sum of a column without a blank counts what it adds, and is now made before the count.
- **An average by member beside the plain sum** (`Engine::items_first`): the measure that goes over the members is computed first, and the sum is added up
  from its scan. An error is still the one of the first measure that has one.
- **Columns of one dimension under a filter** (`Engine::groups_as_one`). Whether the rows left are few beside the groups was asked of every pair
  the columns could make; a station and its name make as many groups as there are stations.

Tests (`preview_eval_one_scan_tests.rs`): each shape against the general evaluator, its scans counted.

### What is not paid again while nothing changed (`preview_plans.rs`, 2026-12-24, G784)

Below some 100,000 rows most of a question's time is around its scan. What depends on the model or on a column's
dictionary alone is therefore found once; what depends on rows, filters or answers never is:

- **The text of a query.** `dax.evaluate` keeps the tree of each query it found valid, by its text and the
  session's revision (`Plans`): the same visual asked again under other slicers of another page, after a
  refresh or a `dax.clear_cache` is neither parsed nor bound again. Any edit makes the session's next revision, which
  shares nothing with the one before; under a server's model roles nothing is kept, since the names a caller may use are
  theirs. At most 256 KiB of texts, 16 KiB each.
- **The order of a small column's texts.** `first_codes` kept the first values of a large column with it; it keeps
  all of them for a column of at most 16,384 values, under the same rule (the rows ordered so far must have cost as
  much). A `TOPN` by town then reads places instead of making a key for each name.
- **The open file.** A command that changes something has the next query look at the source again: its `DataModel` is told by its length and
  CRC-32 instead of a hash of every byte (up to 8 MiB, then samples as before). `dax.clear_cache` changes neither file nor
  model, and no longer counts as an edit there; a project's folder is still looked at.

And what a row or a text costs:

- **Two texts are compared by their letters first** (`letters_order`, `crates/collation/src/linguistic.rs`): what they start with
  alike is passed over, then each character's weight is read from a table until two differ. Only texts whose letters are all
  the same need the other levels of their keys. It holds where a character weighs the same whatever stands beside it:
  a language with no letters of its own, or a text that has none of them (`Tailoring::keeps`: Spanish without `ñ`); Czech `ch`,
  Danish `aa` and Turkish `I` keep their keys. The bytes of a sort key are made without the key for the same texts, now with
  dashes, quotation marks, `€`, Greek and Cyrillic; one long dash used to send a text to the slow way.
- **Rows in order are not sorted** (`sort_by_keys`): `ORDER BY` after a `TOPN` by the same columns, which is what a visual sends,
  compares each row with the next one and makes no key.
- **A row without a value is not made**: when every item of a `SUMMARIZECOLUMNS` comes from grouped scans, whether a row stays is known
  before its names are read.

`cargo run --release -p bicraft-engine --example around_scan -- FILE QUERIES.json` gives, for each question, the time before and after the
evaluation, that of the store's requests and that of the rest; `--page` asks them all after one `dax.clear_cache`, and `--even MS` gives each the same
time under a profiler.

### Relationship indexes and per-model setup (`preview_eval_rels.rs`)

A relationship's code map gives, for each code of one end, the code of the other end that holds
the same key. Building it hashes every key of the dimension, so it costs O(dimension rows). Until
2026-10-24 every query rebuilt it, warm queries included, together with the blank-row flag (does
some key on the many side have no row on the one side?). That cost does not show on the bench's
small dimensions, but on a 2 M-row customer table it dominated every warm query. Analysis
Services builds its relationship indexes when it processes the data, and `ClearCache` keeps
them. The session now does the same:

- **What is kept.** The code map of each relationship end, whether some non-blank key of it is
  unmatched, and whether a column holds the blank code. That last flag is also what a table's
  unique-column test reads, which used to unpack and scan a whole column on every query.
- **How long.** They are built on first use and kept by warm queries. `dax.clear_cache` keeps
  them too, as it keeps the decoded columns, so they count as a precomputation in the cold
  regime, exactly as Desktop's relationship indexes do.
- **Invalidation, at two levels.** First, the whole set is dropped when the model hash or the
  data generation changes: a model edit, a relationship edit (activation, ends, cardinality), a
  culture change, a refresh or another source. Second, each entry names the two columns it was built
  from: a column of the backup by where it is there, so that the entry serves after the column was evicted
  and read again (2026-12-23); any other by its address, the entry keeping it alive so that no other data
  can reuse it; plus the culture whose text identity matches the keys. Data that the
  session does not share, such as a calculation group's rows or a query's own columns, never
  matches an entry. The set is capped at 4,096 entries.
- **Measures.** What an evaluation reads from the text of every measure is kept per model hash:
  the measures fingerprint in the keys of text-keyed results, and whether some measure uses
  `ALLSELECTED`. This holds only when the evaluation runs on the session's own model. A query
  with `DEFINE MEASURE` computes these facts from its own model.
- **No copy of the model.** `dax.evaluate` copies the model only when the query defines
  measures. Otherwise it evaluates on the session's model directly.

- **Tables as large as the facts** (2026-12-24, G728). The dimension's code for each foreign key
  (`Engine::build_lut`) went through an index of the dimension's rows by key. A key without a blank or
  a repeat is numbered as the rows come, so its code gives the row and no index is made.
- **Filters that go from the facts to a dimension** (G728). The keys that the kept rows hold are found by a
  distinct scan on every thread (`codes_met`).
- **Members through a bridge or a relationship filtered both ways** (`preview_eval_fan.rs`, G728 and G490 joined
  on 2026-12-24). `lists_of_keys` asks which lists of members the rows of each key have. Up to 64 lists, one scan marks
  the keys each list meets, reading the bridge's column without writing a list a row, and the bitmaps are read across, 64
  keys at a time (`lists_across`); more, the lists of each key are marked or sorted by key (`members_met`). The first
  sixteenth of the keys tells two things (`Told`): whether listing the members costs more than a scan for each, and
  whether most keys have a set of their own. Such sets are written one after the other; otherwise each is looked for
  among those met before. The exact sums and counts of the groups are then added to a table of all the cells, one for each
  thread (`added`): up to 2^14 cells whatever the groups, up to 2^19 where there are as many groups as cells.
  Past that, or for another aggregation, the groups are sorted by cell (`spread_over`).
  Where the scan would have a group for every two rows or more (a set of members a key, by month), exact sums and
  counts need no groups at all: each row is added to the cells of its members (`rows_added`).
  With more than 4,096 sets of members the rows are first put together by set (`crates/scan/src/routed.rs`): what a
  row reads (its set, the set's members) then stays in the cache.

Tests (`preview_eval_rels_tests.rs`) compare each case against a fresh session holding the same
model and data, and against the reference evaluator:

- the indexes are built once and kept by warm queries and by `dax.clear_cache`;
- they are rebuilt after a measure edit and after a culture change;
- new data in the fact only, the dimension only, or both, including a blank row that appears or
  disappears, never gets a stale result;
- a relationship that is deactivated, moved to another column or made many-to-many is followed;
- the measure facts follow a measure added with `ALLSELECTED` and then removed.

Measured on 2026-10-25. The micro-bench is `rel_micro`, release build, with a 2 M-row customer
dimension and 4 M sales. Every run is a new query (a new selection), and runs with the indexes
kept alternate with runs where they are rebuilt each time. Warm medians:

| Query | Rebuilt per query | Kept | Speed-up |
|---|---:|---:|---:|
| `SUMMARIZECOLUMNS(Client[Segment], "CA", [CA])` | 1,025 ms | 0.23 ms | ×4,400 |
| `CALCULATE([CA], Client[ClientKey] <= n)` (n differs each time) | 1,462 ms | 501 ms | ×2.9 |
| `CALCULATE([CA], Client[Segment] = …)`, `VALUES`, `TREATAS` | 0.03–3.4 ms | 0.03–3.4 ms | ×1.0 (already answered from kept results) |

The 501 ms left on the range filter were the filter itself: a table of the 2 M key values, the
predicate per row, then every kept value looked up again by key. It is now compiled and read from
codes (see "Big dimensions, skewed data and per-query costs" below).

The engine bench (3 interleaved rounds against the previous build) is unchanged within noise at
1 M and 10 M: its dimensions are small, and cold times gain a little. All 22 queries give the
same results as Desktop. These figures use a release build of the bench client. With a debug
client, Q05 at 1 M (2,000 rows returned) takes ~21 ms of wall time, of which 5–6 ms is on the
server; most of the rest is the debug client parsing the JSON.

### Big dimensions, skewed data and per-query costs (`preview_eval_pred.rs`, 2026-10-26)

The bench's dimensions are small and its keys uniform, which hid several costs that grow with a
dimension's rows or a model's size. Two bench variants expose them (`engine-bench gen --variant
bigdim|skew`, [benchmarks](../history/benchmarks-log.md#big-dimension-and-skewed-data-2026-10-26)): a
`Client` dimension of millions of customers with attributes, and Zipf-like keys with a
high-cardinality text column in the fact. What was found and changed, each exact by
construction and checked against the reference evaluator:

- **`RELATED` searched the dimension.** The generic path found the row of the related key by a
  linear search of the dimension's key column, per call: `SUMX(Ventes, IF(RELATED(Client[Fidelite])
  = "Oui", Ventes[Montant]))` hit the work cap at 1 M sales and 200 k customers. It now reads the
  first row of the key's code from a table of the first row of every code of the column
  (`ColData::rows_of_codes`, one pass; a table of the rows: `dax.clear_cache` drops it, new data
  replaces it), the row the search found.
- **Iterators keyed by the related values.** A row iterator evaluated once per combination of the
  codes it reads used the foreign key's codes for a `RELATED` column (one group per customer). A
  foreign key read only through `RELATED` is now keyed by the codes of the related columns,
  through the many-to-one lookup table of the grouped scans (`body_parts`): three loyalty values
  instead of 2 M customers. `SUMX(T, IF(cond, T[a]))` with `a` Currency or whole numbers and
  `cond` reading few values goes further (`conditional_sum`): one grouped sum of `a` by the
  values `cond` reads, `cond` evaluated once per combination met, the sums where it holds added
  (the reference adds `a` on the same rows; the sums are exact).
- **Filters over one column's values.** `CALCULATE([CA], Client[ClientKey] <= n)` is
  `FILTER(ALL(Client[ClientKey]), …)`; Desktop's between slicer writes `VAR __DS0FilterTable =
  FILTER(KEEPFILTERS(VALUES(Client[ClientKey])), AND(… >= a, … <= b))`. The reference built a table
  of 2 M values, evaluated the predicate per row through a row context, then looked every kept
  value up again by its key to build the filter. Now a predicate made of the column, constants
  (pure expressions without columns, evaluated once), comparisons, `&&` / `||`, `AND` / `OR` /
  `NOT`, `IN { constants }`, and measures that are one aggregation (all values at once by one
  grouped scan, as each row's context transition gives them) is compiled into a small tree
  evaluated per value with the evaluator's own comparison and truth functions, on the worker pool
  (`filter_values`). As a `CALCULATE` or `SUMMARIZECOLUMNS` filter it goes straight from codes
  (`filter_codes_arg`): each code of the domain (`ALL`: every code, `VALUES` / `DISTINCT`: the
  visible codes) is kept when the predicate holds for its value; no table is built and no value
  is looked up by key. This equals the reference's filter whenever two codes never share a key,
  which is checked on the column's value index (otherwise the reference runs). A query variable
  bound to such a `FILTER` is left unevaluated until used (DAX variables are lazy); used as a
  filter, it is read from codes in the context it is defined in. Any evaluation error falls back
  to the reference, which reports it (or not, when it stops earlier) as before.
- **Sets of customers** (`preview_eval_tuples.rs`, G240). `VALUES(c)`, `DISTINCT(c)`,
  `ALL(columns)`, `ALLSELECTED(c)` and `FILTERS(c)` are held by column, as the codes of the model
  column, and so are the rows `FILTER`, `EXCEPT` and `INTERSECT` keep of them; `ADDCOLUMNS` puts
  one list of values per new column beside them. The rows of values are built once, when
  something reads them all; the memory cap counts them as rows from the start. For a column whose
  values all have their own key (`tuple_codes`, 64 rows or more), the codes answer directly:
  - used as a filter or iterated with a context transition, no value is looked up by key;
  - `EXCEPT` and `INTERSECT` mark the second table's codes and read the marks
    (`preview_eval_sets.rs`); a second table that is not codes has its values looked up;
  - `FILTER` compiles its predicate over the column, the added columns (`[x]`, which hides a
    measure of that name) and what the next item computes for every row (`filter_values`).
- **One value per customer** (`preview_eval_manyrows.rs`, G240). Over such a table, each row's
  context differs from the others by its own code only. Besides a direct aggregation, these are
  one grouped scan for all rows (`each_composed`), inline or through measures:
  - `CALCULATE(aggregation, filters)` whose filters read no row: a first purchase date whatever
    the period. They may be `ALL`, `REMOVEFILTERS`, `ALLEXCEPT`, a column compared with a constant
    and, since 2026-12-23, any filter without a measure, `ALLSELECTED` or a column of the row:
    `KEEPFILTERS`, conditions of several columns, periods, `FILTER` of another table
    (`alike_filter`). The contexts of the first and the last row are built by the general code. Both
    must filter the column by the row's own code alone and be the same otherwise, or be the same
    without the row's filter, which gives one value for all (`FILTER(Sales, …)` replaces it), else
    every row is evaluated on its own;
  - `RANKX(ALL(columns), aggregation)` when the iterated columns, or the grouping's in
    `SUMMARIZECOLUMNS` (`vector_rank`), are among those of `ALL`: every row ranks among the same
    sorted values (`rank_values`).

  An evaluation error, a calculation group, an outer row context or any other form takes the
  general path.
- **One code of a column visible.** `HASONEVALUE(Produit[Produit])` or `VALUES` in each cell of
  a grouping by that column scanned the table once per cell (the cell's filter is one code): with
  100,000 products, 100,000 scans. When every filter of the context is one code of the column
  itself, the answer is that code when some row holds it (`values_of_one_code`), without a scan.
- **Implied filters of a context transition over a key.** `AVERAGEX(VALUES(Client[ClientKey]),
  [CA])` in each segment's cell ran one grouped scan per segment. When the iterated column has
  one row per value and every iterated value's row passes the context's filters on its table,
  those filters select that one row either way: they are dropped from each row's context
  (`drop_implied_filters`), and one grouped scan serves every cell.
- **Distinct counts of many groups.** A grouped distinct count kept one bitmap of the column's
  codes per group: 100,000 customers × 3.3 M order numbers would need 41 GB, so it fell to the
  per-cell path (120 s at 1 M sales). Beyond 64 MiB of bitmaps, the groups' distinct codes are
  kept as sorted lists built from the (group, code) pairs met ([`distinct_lists`](#distinct-counts-cratesscansrcdistinctrs-2026-12-23)),
  whose size follows the rows, not groups × codes; counts, unions of groups and coarser groupings read
  them as they read the bitmaps. A union of groups (a period of many days) marks their codes in one
  bitmap of the column's codes when they are at least one per 128 codes of the column and the
  bitmap fits what the query may still use, and sorts them together otherwise
  (`SparseDistinct::count_union`, G237; [benchmarks-log.md](../history/benchmarks-log.md#distinct-counts-over-periods-2026-12-22)).
- **The first query on a big dimension.** It built the relationship map of 2 M keys by hashing
  every key of both ends (~1.3 s at 10 M sales): whole-number keys within ±2^53 in a dense range
  (surrogate keys) now use a table indexed by key (`build_ints`, the same map as the hash: a test
  compares them), and a fresh process answers its first visual on the `bigdim` variant in
  0.35–0.45 s instead of 1.7 s. A column's sort ranks (what `MIN`, `MAX`, `TOPN` and orders read)
  sorted the dictionary with two copies of the values, and their lower-cased text, per comparison:
  the sort keys are now computed once and sorted with ties by position (the stable sort's order):
  `MAX(Ventes[ClientKey])` over 2 M keys 2.4 s → 0.39 s, over the standard 10 M file's 1 M keys
  0.97 s → 0.18 s.
- **Sorting many rows** (`preview_sort.rs`, G233). A visual's rows, `ORDER BY`, `SAMPLE`,
  `TOPNSKIP`, `SUBSTITUTEWITHINDEX`, the Data view's sort and a filter's value list made both
  rows' collation keys at every comparison. They now go through one sort: keys sampled from the
  rows part them into blocks of about 4,096 that follow one another, then each block is sorted on
  the scan pool. A row's keys are made at most twice (to find its block, to sort the block) and
  only the blocks being sorted hold theirs, so memory follows the threads, not the rows. Ties go
  by position, the stable sort's order. A NaN has no place among the numbers: a sort that meets one
  is done by comparisons as before.
- **Rows ordered by whole numbers** (`preview_eval_places.rs`, 2026-12-24, G722). `ORDER BY` and the rows a `TOPN` keeps
  turn each key into numbers that sort as it does, side by side in 128 bits: a double's bits, or a text's place among the
  different texts of its key, whose collation keys are made once for each text and not once for each row; up to 4,096 rows, a text
  after other keys is looked at only for the rows those keys leave together. A key of
  mixed kinds, a NaN, more than 4,096 texts with fewer than four rows each, or more than 128 bits go the way above.
- **Ranks and ends of a large column** (`preview_eval_ranks.rs`, G233). A column's ranks
  (`rank_table`, and `rank_classes` for a visual's order) are sorted the same way: keys made by
  blocks, never all held. What needs only an end of the order does not rank the column.
  `MIN` and `MAX` over a whole text column read its dictionary once on the scan pool, each block
  keeping its best key (`end_code`), and the code found is kept with the column.
  `FIRSTNONBLANK` and `LASTNONBLANK` order the first 64 values, tied ones included, and the
  others only when none of those answers (`InOrder`). A `TOPN` whose first key is a text compares
  only the rows whose key is not after the last one kept (`first_texts`), when the rows kept are
  few beside the table. The rows are read in up to eight parts a thread, each keeping as many keys
  as rows are kept, so values that come in a dictionary's order do not leave their long texts, or
  all the first ones, to one thread. Since 2026-12-24 a key is made once, and twice only in the parts
  that left out keys which may be tied with the last one kept; the texts of a stored column are
  decoded on every thread too (`first_by_code`).
  `MIN` and `MAX` over some rows (a filter; 2026-12-23) find the codes those rows hold, then the
  best of them the same way (`end_code_among`), without the ranks. What they compared is counted
  on the column: past twice its number of values the column is ranked, once, and the groups of
  the filters' columns answer the next ones (`ends_by_comparing`), so a matrix of such measures
  costs at most about twice its ranks. By group, under a filter that leaves at most a quarter as
  many rows as the column has values, only the values those rows hold are ranked (`few_ranks`,
  2026-12-23); without one, `MIN` and `MAX` by group rank the column, once.
- **A `SUMMARIZE` past its limit** (`groups_past`, G233). The 2,000,000 rows a table may hold were
  checked once every row was read as values and grouped. When the grouping's columns could make
  more, its groups are first counted from the columns' codes (through the relationships for
  related columns), as distinct 64-bit hashes of the values: a hash collision or a column left
  out only lowers the count, so nothing that fits is refused. Since 2026-12-23 this serves only the
  groupings the next entry does not read.
- **A `SUMMARIZE` within its limit** (`preview_eval_groupcodes.rs`, G233, 2026-12-23). The rows of a
  model table are grouped by the numbers of their values: each column's values are numbered once
  (one number per stored value), a related column's through its key's values, and a row's group is
  its numbers combined in 64 bits. Only the first row of each group is read as values, and
  the rows of each group are listed only for the expressions to evaluate over them. `ROLLUP`'s
  levels are made the same way. A column with more than twice as many values as there are rows and a
  grouping past 64 bits still read every row as values.
  Its expressions, when each is one aggregation of the table summarized (`SUM(Sales[Amount])`), are
  one scan for all the groups. A column `ADDCOLUMNS` added to the rows has its values numbered as
  they are met.
- **Per query, on a large model** (200 extra tables of 20 columns, 2,000 measures,
  `query_overhead_micro`): the query was validated against a copy of the model holding the
  query's result and variable tables (2.6 ms for the copy alone), then parsed a second time,
  and the evaluator's registry of tables, columns and relationships was rebuilt (0.77 ms). Now a <!-- perf-guard: ok (BIcraft's own timings) -->
  query without `DEFINE TABLE`, `COLUMN` or `MEASURE` (Desktop's visual queries) is validated
  against the model with those tables beside it (`Names::Overlay` in `bicraft-dax`: the same
  diagnostics as against the copy, checked by a differential test), the parse comes back with
  the validation (`validate_query_parsed`), and the registry is kept by the session for its own
  model, by model hash (any edit builds it again; a query with its own measures builds its own;
  calculation groups, which hold parsed expressions, are still read per query).

  | On that model | Before | After |
  |---|---:|---:|
  | Validation of a card query | 2.59 ms | 0.07 ms |
  | Evaluator setup (`Engine::new`) | 0.77 ms | 0.12 ms |
  | `dax.evaluate` of `ROW("x", 1)` | 1.33 ms | 0.22 ms |
  | `dax.evaluate` of a card over a chain of 20 measures | 4.27 ms | 0.56 ms |

In-process timings (`variant_micro`, release with the fast profile, 4 M sales, 800,000 customers
or 100,000 skewed products, cold = `dax.clear_cache` before each run, median of 3; the machine was
shared, so ±20 %):

| Query | Before (cold) | After (cold) |
|---|---:|---:|
| B11 `SUMX` with `RELATED` to the customers | 6,394 ms (after the `RELATED` fix; refused before) | 48 ms |
| B07 `CALCULATE` with a range on the customer key | 458 ms | 21 ms <!-- perf-guard: ok (BIcraft before and after) --> |
| B06 Desktop's between slicer (variable) | 617 ms | 40 ms <!-- perf-guard: ok (BIcraft before and after; B06 is a query name) --> |
| B10 customers over a threshold (`FILTER(VALUES(key), [CA] > x)`) | 544 ms | 157 ms |
| B09 average per customer by segment | 639 ms | 231 ms |
| S10 table by customer with a distinct count of orders | 120,550 ms at 1 M | 239 ms |
| S12 `RANKX` over 100,000 products, `TOPN 501` | 10,802 ms at 1 M | 691 ms |

Tests (`preview_eval_bigdim_tests.rs`): every query of both variants, cold and warm, against the
reference evaluator on small data (`variant_*_matches_the_reference_evaluator`); the compiled
filters with every operator, blanks, measures, outer filters, lazy variables, conditional sums,
and the errors the reference reports or does not (`variant_compiled_filters_match_the_reference`);
distinct counts forced to sorted lists (`variant_sparse_distinct_counts_match_the_reference`,
and a kernel test against the bitmaps in `bicraft-scan`); `RELATED` over a dimension of 70,000
customers and the tables of values with codes after new dimension data that renumbers the codes
(`variant_related_over_a_big_dimension_follows_new_data`); the registry after a relationship made
inactive, then bidirectional, and a new column, against a fresh session
(`registry_follows_model_edits`); in `bicraft-dax`, validation with and without the copy of the
model on queries with variables, `ORDER BY`, `START AT`, query tables and measures, and errors
(`queries_validate_the_same_without_a_copy_of_the_model`).


## Aggregations

Automatic aggregations derived from the report (G32): small pre-grouped copies of a fact table,
chosen from what the report's visuals ask, that answer the storage engine's grouped scans in
place of the fact when they can do so exactly. Like Power BI's user-defined aggregations, but
derived, built and checked by BIcraft itself, with no table added to the model and nothing
written to the user's files (they are kept between sessions in a cache folder of BIcraft's own,
see "Kept between sessions").

### Derivation (`crates/engine/src/aggs_derive.rs`)

A deterministic function of the report and the model (no data, no randomness, no agent). For
each visual of each page:

- **Grouping columns**: the visual's bound columns (any role).
- **Filter columns**: the columns of the report's, the page's and the visual's filters (with or
  without a condition: a filter card can be set later), and of every slicer of the same page.
- **Measures**: the bound measures (model and report measures) and implicit aggregations, with
  their dependency closure (measures referenced by measures, to a depth of 32). In a measure's
  DAX:
  - a column under an aggregation function (`SUM`, `AVERAGE`, `MIN`, `MAX`, `COUNT`, `COUNTA`,
    `COUNTBLANK`, …) is a **value column** of its table, which becomes a **fact**; under
    `MEDIAN`, `STDEV.S`, `STDEV.P`, `VAR.S`, `VAR.P` (or a PBIR `Median`, `StandardDeviation`,
    `Variance`) it is also a **spread column**;
    `COUNTROWS(T)` makes `T` a fact; `DISTINCTCOUNT(T[c])` (and a PBIR `Count`) makes `c` a
    **distinct column** of its table, and so does `COUNTROWS(SUMMARIZECOLUMNS(T[c], "n", …))`
    (possibly under `CALCULATETABLE` filters, which are read as grain columns): the storage
    engine counts the distinct values of `c` there; when the item is `SUM(T[s])` (directly or
    through measures), the groups whose sum is blank are not counted, so the pair (`c`, `s`) is
    a **distinct column over the rows where `s` is not blank**;
  - a row iterator over a table (`SUMX(T, …)`, `AVERAGEX`, `MINX`, `MAXX`, `COUNTX`,
    `FILTER(T, …)`) makes `T` a fact; its own columns read in the body are value columns, columns
    of other tables (`RELATED`) and its `FILTER` predicate's columns are grain columns;
  - a column read anywhere else (a `CALCULATE` filter argument, `VALUES(c)` iterated by
    `SUMX` / `AVERAGEX` / `RANKX`, `ALL(c)` as an iterated table, `TREATAS`) is a grain column; a
    column only removed (`ALL`, `REMOVEFILTERS`, `ALLEXCEPT`, `ALLSELECTED` as `CALCULATE`
    modifiers) is not;
  - the date column of a time-intelligence function (`TOTALYTD`, `DATESYTD`,
    `SAMEPERIODLASTYEAR`, `DATEADD`, `PARALLELPERIOD`, `PREVIOUS…`, `NEXT…`) is a grain column:
    the date sets those functions produce are aligned on days.

A visual's **requirement** for a fact `T` is its grain columns that reach `T` (a column of `T`,
or of a table at the one end of a chain of many-to-one relationships from `T`), plus its value
columns of `T`. A column whose filter does not reach `T` is dropped (it changes nothing); a
column reached by several paths leaves the visual uncovered for `T`.

In the engine, each grain column of a dimension is expressed on the fact column it is reached
through (the foreign key): the **class** of a code of that fact column is the combination of
the codes of the grain columns reached through it (`Ventes[ProduitKey]` → (`Categorie`,
`SousCategorie`)); a grain column of `T` itself, or the key the relationship points to, makes
the class the code itself. An **aggregation** is a grain (for each grain fact column, its class
map) plus, per row (one non-empty combination of classes): the fact's rows, and for each value
column its non-blank count, its exact sum (Currency and whole-number columns whose sums the
storage engine computes exactly; kept in 64 bits when every sum fits, and the count of the
values summed kept only when it differs from the non-blank count) and its lowest and highest
value; for each distinct column, a **bitmap of the column's codes** met in the row's rows; for
each value column that is a spread column or holds real numbers (no exact sums), the **rows per
code** of the column in the row's rows (sorted `(code, rows)` pairs), when the dense histogram
that builds them fits the storage engine's histogram cap (groups × codes ≤ 2^22) and they take
at most a tenth of the fact's rows in pairs and what the byte budget leaves (else the
aggregation keeps none for that column, and the fact answers what needs them).

A distinct column of the fact is not part of a visual's grain: the visual's grain is what it
groups and filters on, and the distinct count is answered by the bitmaps of an aggregation at
that grain (a distinct column of another table, `DISTINCTCOUNT(Produit[Categorie])`, joins the
grain as before).

### Selection: the size rule

- Facts under **100,000 rows** get no aggregation (a scan is already sub-millisecond).
- A candidate's size is **estimated** before it is built: `P · (1 − e^(−N/P))` rows, `P` the
  product of its class counts and `N` the fact's rows (the expected number of distinct
  combinations of independent uniform keys); its exact size is known once built.
- **Each aggregation: at most N / 10 rows** (at least ten times smaller than the fact), and at
  most 2^24 combinations of classes (it is built by one dense grouped scan per statistic).
- **All aggregations of a fact: at most N / 4 rows together, and at most 8 of them**, and at
  most **1 GiB** of estimated memory (a quarter of the session's memory budget under one,
  `docs/dev/beyond-ram.md`): a candidate's bytes are its estimated rows times 4 bytes per grain
  column, 8 for the row count and 24 per value column. The background job and
  `dax.aggregations {build}` therefore build the same plan, which the job's 1 GiB stop no longer
  cuts short.
- **Distinct counts.** After that choice, the needs of the visuals that count the distinct
  values of a fact column are grouped by grain; a grain whose distinct columns are not already
  in the grain of a chosen aggregation gets an aggregation of its own with their bitmaps
  (`'Magasin'[Region] (distinct 'Ventes'[ClientKey])`), when its bitmaps take at most half a byte
  per fact row (estimated rows × the column's codes / 8), all of them at most one byte per fact
  row and what is left of the memory budget, at most 8 such aggregations, and its dense build
  scan fits the storage engine's state cap. A distinct column over the rows where a summed
  column `s` is not blank gets bitmaps of its own in that aggregation
  (`(distinct 'Ventes'[ClientKey] where 'Ventes'[Montant])`), under the same caps, only when
  `s` has blank values (otherwise the rows are all of them and the plain bitmaps answer).
- Candidates: every visual's grain, the union of every pair of them and the union of all.
  Greedy choice (Harinarayan, Rajaraman and Ullman, SIGMOD 1996): at each step the candidate of
  largest benefit, the benefit being the sum over the visuals it covers of the rows saved (rows
  of the smallest chosen aggregation covering the visual, or of the fact, minus its own); ties by
  size, then by name; until the budget, 8 aggregations, or no candidate saves rows.
- An aggregation covers a visual when it has every grain fact column of the visual with the same
  grain columns or more (or the fact column itself).

The result is a small hierarchy: a coarse aggregation is built from the smallest finer one
already built (its rows folded), the finest from the fact.

### Planning (`crates/engine/src/preview_eval_aggs.rs`)

Every grouped scan of the storage engine (`compute_with`: the cached aggregations behind
`SUMMARIZECOLUMNS` cells, iterators with context transition, `RANKX`, `SUMX(FILTER(T, p), c)`,
`SUMX(T, a * RELATED(b))`, prefetched sums) first asks the aggregations of its fact. A scan is
**covered** by an aggregation when:

1. it selects rows only by allowed-code bitmaps over fact columns (no row mask), each over a grain
   fact column and **constant on each class** (all the codes of a class allowed, or none);
2. each grouping column maps from a grain fact column through a code table that is **constant on
   each class**;
3. the aggregation is derivable: `COUNTROWS`, `COUNT`, `COUNTBLANK`, `MIN`, `MAX`, `SUM` and
   `AVERAGE` (exact sum and count); `DISTINCTCOUNT` of a grain fact column whose class is its
   code, or of a distinct column of the aggregation (the bitmaps of the rows selected, per
   group, are OR-ed: the codes met in a union of rows are the union of the codes met in its
   parts), and a distinct count whose rows are also selected by "the summed column `s` is not
   blank" (the predicate `COUNTROWS(SUMMARIZECOLUMNS(c, "n", SUM(s)))` adds: a bitmap equal to
   "the codes of `s` whose value is not blank") from the bitmaps kept over those rows, that
   predicate set aside and the others constant on the classes; `SUM` and `AVERAGE` of a
   real-number column, and `MEDIAN`, `STDEV.S`, `STDEV.P`,
   `VAR.S`, `VAR.P` of any column, from the aggregation's rows per code, **only when the scan
   itself would compute them from a histogram** (groups × codes ≤ 2^22): the rows per code of
   the rows selected, per group, are the sums of the aggregation rows' counts, so the histogram
   is the scan's, and the value computed from it (the same function, `finish`) has the same
   bits;
4. its columns are the columns the aggregation was built from (same model column, same
   dictionary, same data generation).

The smallest covering aggregation answers; otherwise the fact is scanned, as before. The check is
made on the request's own code tables, so it holds whatever the filters, the relationships
activated (`USERELATIONSHIP`, directions) or the time-intelligence date sets: a set of dates is
covered by a month grain exactly when it is a union of whole months. Exactness: the rows a
covered request selects, per group, are unions of aggregation rows, and counts, exact integer
sums, minimums and maximums of a union are those of its parts; a distinct count of a grain column
whose class is its code counts the classes present. The answer is the entry the scan would have
produced (same sums, counts, ranks, bitmaps), so everything above it (folding of code sets,
totals, caches) is unchanged. A whole-column sum without filter or grouping keeps the segments'
statistics (faster).

**What stays on the fact, and why.** A sum of real numbers whose histogram would not fit (a
column of many values under a grouping: groups × codes over 2^22) is computed by the scan: the aggregations
keep no sum of doubles. They could since those are exact (2026-12-24, G772).
They keep no sum of squares either: `STDEV` and `VAR` of a column of many values are made by a scan of
the facts ([Deviations](#deviations-cratesscansrcmomentsrs-2026-12-29-g1122)), from the rows of each value where the
aggregation has them, to the same bits. `MEDIAN` of such a column has no histogram in the scan (lists of values, above),
and keeps none in the aggregations.

### Building and keeping

- **Never on a query's path.** A query never plans nor builds aggregations: the first storage
  request over a fact of at least 100,000 rows that has none notes the fact, the query is answered
  from the fact as without aggregations, and when its evaluation ends a **background job** starts:
  on its own thread, over the same decoded data (the backup and columns already open are shared,
  the columns it decodes are handed to the session), it derives the plan and builds every
  aggregation, the finest first, with a quarter of the machine's threads (`BICRAFT_AGG_THREADS`,
  on a background worker pool of their own, so a query's scans never wait for a worker behind the
  job's)
  and at most 1 GiB of aggregations per fact, and only while the session is idle (no evaluation
  in flight and none ended in the last 200 ms; checked before each of its scans, so a query that
  arrives waits for at most one scan of the job). Queries keep scanning the fact until the job is
  done; the next query then installs its result (a non-blocking check) and uses it. A job is
  cancelled as soon as its key is out of date (new data, model or report: its result is dropped,
  never installed). After `model.refresh`, the job starts once the refresh's answer is sent
(below), or else with the first query over the new data.
  `dax.aggregations {"build": true}` plans and builds them at once in the foreground (the bench
  and the tests).
- Data: those the session reads (PBIX `DataModel`, PBIP `cache.abf`, BIcraft's own snapshot).
- **Never written into the user's files**: not into `cache.abf`, the PBIX, the project or
  `.pbi/bicraft-data.bin` (its format has no versioned section to carry them, and a new version
  would make older snapshots unreadable). They live in the session's memory, as the decoded
  columns do, and are **kept between sessions** in BIcraft's own cache folder (below).
- **Built eagerly after a refresh.** Once `model.refresh` succeeds and its answer is sent, a
  background job starts for every fact the report needs (its rows counted by the job), without
  waiting for a query to want them; like every job it works only while the session is idle.
  `BICRAFT_AGG_EAGER=0` turns this off.
- **Keyed by** the data's generation, the model's hash and the hash of the report's derived
  requirements: new data (a refresh, a new `cache.abf`), any model edit (a measure, a column, a
  relationship) drops them all, and they are derived again. A **report edit** that changes what
  visuals need (a field, a filter, a slicer, a page) keeps the model and data: the requirements
  are derived again and the selection re-run, and every built aggregation whose (fact, grain,
  aggregated columns) is selected again is **kept** (the same table, not rebuilt; the pool lives
  in the state of one model hash and data generation, so only an exact match is reused); only the
  new ones are built (by the background job, or at once by `dax.aggregations {"build": true}`),
  and those no longer selected are dropped. At 10 M rows, adding one visual with a new grain to
  the bench report: 5 of 8 kept, 3 built, 0.75 s instead of 1.55 s (median of 3; 0.57 s of it is
  the re-run selection, which recomputes its class maps). `dax.aggregations` reports
  `built_tables`, `reused_tables`, `rebuild_ms` and, per aggregation, its `id`, `reused`,
  `spread` (its spread columns) and `histograms` (the columns whose rows per code it keeps). The columns are recognized by model column and
  dictionary size: the same model and data generation decode the same codes (decoding is
  deterministic), so an aggregation built by a job serves the columns a query decoded itself.
- `dax.clear_cache` keeps them: they are data, like Power BI's aggregation tables, and the bench
  publishes them as a precomputation, with their size and build time.
- `dax.aggregations` reports the derivation (requirements per visual, the grains chosen, sizes,
  build time, requests answered) and turns them off or on for the session (`{"enabled": false}`);
  `BICRAFT_AGGREGATIONS=0` turns them off by default.
- **Free without aggregations.** `BICRAFT_AGGREGATIONS`, `BICRAFT_AGG_MIN_ROWS` and
  `BICRAFT_AGG_SYNC` are read once per process (the session's settings, which tests set, come
  first); each evaluation resolves the smallest fact with aggregations once (`usize::MAX` when
  off), and a storage request over a smaller fact returns before any other work.
  `Session::background_work` takes no lock and synchronizes nothing unless a flag says it has work
  (a query wanted aggregations, `dax.aggregations` ran, or the session changed while it has
  aggregations); the model hash is computed lazily (when a query or a job needs it), streamed into
  the hasher. Measured on 1 M rows, fresh sessions (the first query of a newly opened file, 10
  sessions per query, 3 rounds): with and without the bench report applied first (56 report
  commands), before and after, the four cells are within run-to-run noise (about ±5 %); the
  synchronization the report commands triggered costs about 0.1 ms in all (`background_work_is_free_without_aggregations`
  counts locks, synchronizations and model hashes).
### Kept between sessions (`crates/engine/src/preview_eval_aggs_disk.rs`, 2026-12-01)

The aggregations a session builds for a fact are written to one file of a per-user cache
folder, `aggregations` ([What is kept on this computer](#what-is-kept-on-this-computer-cratesenginesrckept_herers-2026-12-28-g976) says where, and when none is).
A later session over the same data reads them back instead of building them: the
background job (or `dax.aggregations {build}`) plans as usual, then takes from the file every
aggregation the plan selects (same grain, value and distinct columns, spread columns and
conditioned distinct columns, as a report change does within a session), and builds only the others; the file is written again when it built any.

- **The file's name is its key**: a hash of the **data's identity** (the size and CRC-32 of the
  PBIX's `DataModel` part, the ZIP's own for a part left in the file and computed once
  otherwise; or the paths, sizes and modification times of a project's `cache.abf` and data
  snapshot), the **model's structure** (tables and their partitions, columns with their types,
  expressions and sources, relationships with their activity, direction and cardinalities:
  not measures, formats or report objects, which hold no data), the fact and BIcraft's version.
  New data, another structure or another version of BIcraft find no file and build them again.
  Data without an identity (no source file, tables loaded from their partitions, rows given in
  memory) is never kept.
  Nor are the aggregations of a model with a table or a calculated column that is computed in the session because the stored data do not hold it
  (a project's new column before its refresh): it is of the measures it reads and of the day too, which the key does not say (2026-12-28, G1032).
- **Read as hostile input**: every count is checked against the bytes left before anything is
  allocated, every column must exist in the model with the dictionary size it was built with,
  every class, key and code must be in range, each aggregation's rows must add up to the
  fact's, the rows per code of each row must be increasing codes of the dictionary with positive
  counts adding up to the row's fact rows, and a CRC-32 of the whole file must match (the
  format's version, in its first bytes and its name, changed on 2026-12-02 for the rows per
  code and the conditioned bitmaps: older files are not read). A file that does not match is deleted and
  the aggregations are built again.
- Written whole to a temporary name, then renamed; for their owner only, and not read from a folder others may write in (2026-12-28).
- The file begins with the paths of the files the data came from (2026-12-28; older files are not read): it goes with them, and those made of what
  the same files held before go when it is written.

### Measured

On the engine bench (`docs/history/benchmarks-log.md`, "With and without report-derived aggregations"), with
a bench report of one page per query: 8 aggregations per size, 14–18 % of the fact's rows; the
cold median is about twice as fast with them at 1 M and about nine times as fast at 100 M, start
and warm unchanged, 22/22 identical. Since 2026-12-01 (`docs/history/benchmarks-log.md`, "Distinct counts,
compact and kept aggregations"): the distinct counts of Q07 and Q18 are answered too (every
scan of the bench report), the aggregations take half the memory, and a second session reads
them back instead of building them. Tests: `aggregations_*` in `preview_eval_aggs_tests.rs` (derivation,
exactness on the bench's shapes, random differential test against the fact cold and warm, one
invalidation test per change, the background job, on / off, aggregations kept across report
changes in the foreground and by the job) and the real-file trial
(`BICRAFT_AGG_TRIAL=<project.pbip>`, ignored by default). `BICRAFT_AGG_SYNC=1` (with
`BICRAFT_AGG_MIN_ROWS=0`) builds them in the foreground on first use, to run the oracles and the
other tests through them.

## Columns of an import made ready when they are read (2026-12-27, G927)

`table.import` reads every row, checks and converts it, and says what is wrong as it always did. What a column needs beyond that to answer (its distinct values, a code for each row,
the codes packed) is done when a question first reads it.

- **Kept meanwhile** (`crates/vertipaq/src/later.rs`, `GrowingColumn::append_later`). Whole numbers, days, and doubles that are whole numbers of a hundredth, a ten-thousandth or a millionth, as their distance to the least of their chunk, in one, two or four bytes; they come back to the bit.
  Moments are whole numbers of days, minutes, seconds or thousandths of a second in the same way. A column that a Parquet file gives by a dictionary, as the entries and the codes of the file, from four rows for each entry on. Texts that repeat within their chunk, with the codes of the thread that read them.
  Numbers that go in none of these, by the codes of those of their chunk when 2,048 of them say that they are few, else as they came. Other rows are coded or wait as those of a refresh do. Chunks under
  32,768 rows (CSV) are gathered first: a piece of memory for each would keep what lies between them from the system.
  Texts are hashed when somebody tells them apart, not while they are read; whether half of a chunk's come again, which keeps each once, is told by 4,096 of them.
- **By the thread that read them** (2026-12-28, `KeptRows`, `SourceOptions::later`). The thread that decodes some rows of a Parquet file puts them in few bytes at once, while they are in its cache, and no row is numbered during an import any more. Truth values, moments and amounts go there from the page without a cell or a double
  in between. The thread that keeps the column copies each piece: left where four threads made them, among what they take and let go of, the pieces held up to half as much memory again from the system (the copy costs 1 to 2 % of the loading).
- **Long texts stay in the pages** (`TextValues::Pages`, `TextPart`). A page of 128 KB or more, once decompressed, is a buffer of the column; the pages shorter, or cut between two ranges of rows, are copied one after the other. When a file gave its dictionary up, which says that nearly every text differs, the texts of the rows before that are put one after the
  other as those of a plain page; they were looked up one by one, and so were all those of the range.
  Long texts that come again all the same, on other pages of the range, are kept once each (`TextRows::shared_pages`): 4,096 of them, taken from everywhere, say so. They are compared as bytes.
- **Whole numbers near the first one** (2026-12-28, `near_one`). A chunk of whole numbers that are all less than 2^31 from its first one, wherever that is, is put in few bytes by sums and comparisons of four bytes; they went through doubles, with
  comparisons of eight bytes that a processor without the newer instructions does in several steps.
- **Keys seen as they were read** (2026-12-28, `GrowingColumn::has_keys_as_read`). The check of the "one" side of a relationship gave codes to the whole column to know that no value comes twice. Whole numbers kept so are looked at with a bit for each number
  between the least and the greatest, the chunks whose numbers are apart on several threads: a column of ten million ids is no longer numbered by `relationship.add`. A blank, a number met twice, or numbers more than 64 places apart for each row go on
  as before, which names the row.
  A row whose text is its own has no code until somebody asks for it (`RowCodes`).
- **From the page to these bytes** (2026-12-28, `KeptRows::of_wholes`, `of_few_indexed`, `of_few_texts`). The reader of a Parquet file gives numbers, days, moments and codes in one, two or four bytes at once ([parquet.md](../formats/parquet.md)); the column takes them as they are. Doubles that are
  whole numbers of a power of two of one (numbers that were of four bytes, steps of a sensor) take four bytes too.
- **Made ready** (`preview_store_waiting.rs`, `LiteralTable::waiting`). `Ctx::column` makes the column, on every thread, and whoever else wants it waits. The column is the one that appending each chunk makes, to the code: `growing_tests.rs` compares them on random rows.
  - *Numbers near one another* (`firsts.rs`): a table has a place for each number between the least and the greatest; every thread writes there the first row it meets, if it is earlier than the one written. The numbers in the order of these rows are the distinct values. No hash, no order between threads.
  - *Few numbers far apart*: the same table, the place found by the hash. Many far apart are shared out by hash first (`growing.rs`): one large table takes twice the time, waiting for the memory at each row (tried, left out).
  - *Texts and codes*: the distinct values of each chunk are looked up in the column, one chunk after the other, then the rows get their codes on every thread. Half a million of them at most in all: past that, or when some chunks have codes and some do not, as in a file whose dictionary was given up, every chunk is put in one form first, on every thread (`later::alike`).
  - *Numbers with more places between them than twice the rows* (2026-12-28, `Held`): a bit for each place says first which some row has, and the table has a slot for these alone. It took four bytes a place, up to sixteen a row.
- **Those of a question together** (`preview_eval_readied.rs`). The columns that a query or a visual names, with the measures it calls and the relationships between its tables, are made side by side before it is evaluated. One too many costs what making it later would; one missed is made when it is read.
  Those that the words of the question only add up, compare with numbers or search are left as they are. Under a memory limit, which the MCP server always has, those are made side by side, the longest first, for which eight times what they hold is free beside the others; the rest when they are read.
- **In the background** (`make_ready`), once the answer of the command is sent and no evaluation ran for 200 ms. A task that is due waits while a question runs, unless the question waits for that very column. The work ends with the table. A session that closes after one answer does none of it.
- **Read as they were kept** (2026-12-27, G927; `crates/vertipaq/src/asread.rs`, `preview_eval_batch_asread.rs`, with the plan by blocks). A sum, an average, a count, a least or a greatest by the columns that rows lead to
  reads the numbers of a column as the import kept them, whatever their form: distances, the entries of the file's dictionary, rows as they came, rows numbered already. No code is made for them. So does a filter that keeps a range of the numbers of a
  column, or its blanks, or all but them, or the texts of a column of ids that hold a piece of text: it is judged by row, and is then a filter of rows on that column. The sums are those by code to the bit, since they are exact whatever the order.
  - *What asks for the codes*: a column that groups or relates tables, a count of different values, a text compared by its case, a column that a role may hide, a cell whose result is a zero where the column has zeros with a sign, a number that is no number in a column a range is asked of, a cell count past one for sixteen rows, a many-to-many relationship on the way to a group. The column is then made ready, on every thread.
  - *How long*: a question reads a column so as many as eight times. The next one has its codes made when each chunk has its values told apart: the codes then cost little more than one such reading, and a pass over them is several times faster. Else numbering the rows takes what some eight readings do, and four questions read them before that. A column with a number
    of its own on nearly each row (98 % of 8,192 rows taken from everywhere) is always read so: its codes make no sum faster. The background makes them all sooner when the session is idle.
  - *Looked for among the rows* (2026-12-29, G1128). A few texts or a number given by a filter, and the blanks, in a column whose chunks have not told their values apart: the last eight bytes of a text say no for nearly all of them, and no text gets a hash. The rows found are kept with the column, 32 lists of 1,024 rows at most. Texts are compared so where
    the language tells them by their bytes, or by these but for the case of ASCII letters. A range is turned into the least and the greatest distance it holds for in each chunk, and one, two or four bytes a row are compared with these.
  - *The number of each row* (2026-12-29, G1128; `WaitingColumn::by_row`). An expression over the rows reads a column of many different numbers as one number for each row, made on every thread; a column made ready later has the same. Three quarters of 8,192 rows taken from everywhere must have a number met once, and those met twice say that there are 65,536 different ones or more. One such column
    of whole numbers or amounts beside columns of few values keeps its codes: the sum by the codes of the others is several times faster.
  - *Most rows numbered already*: such a column is numbered to its end when it is first read. Its codes are packed, and reading them back in pieces takes longer.
  - *The switch*: numbers that go by a place or a small table are read by who numbers them, so a question goes on reading them meanwhile; others are given to who numbers them once nobody reads them, and a question that still does keeps its own.
  - *For members a row leads to several of* (2026-12-28, G927, `Engine::by_classes`, `dealt`): through a many-to-many relationship, the numbers are added up by class of members, as the scan by codes does, then each class to its members.
  - *A filter over all the values* (`FILTER(ALL(T[c]), …)`, `DISTINCT`) waits for no code either, as one over those shown; nor does a filter on the key of a relationship with a table that the question does not name.
  - *The least and the greatest* of a column that has its codes, a number for every four rows or more, and whose order nobody made: the first question that asks for them
    looks among the numbers of the rows, and the next one has the order made, which takes a sort of them all but answers at once from then on. Numbers that rise are in order already.
- **Numbered chunk by chunk** (`GrowingColumn::by_chunks`, `ColData::of_chunks`). Where each chunk told its own values apart and they are few, the packed codes are written straight from the chunk's: two copies of four bytes a row less.
- **A count of rows** reads no column; under filters it reads one that is ready, one of a relationship, or the smallest.
- **What the first of its kind made one by one** (2026-12-28). The order of a column's numbers, for a least value, a rank or a sort, no longer compares them: a number and its code go in eight bytes when the numbers are whole, amounts or seconds not too far apart, and these are sorted on every thread (`sort::numbers`). The codes of a text key
  in the table it leads to are found from the side that has fewer values (`build_from_few`), the other side's looked up on every thread.
- **A text looked for in a column that is ready** (2026-12-29, G1128) is compared with those in memory on every thread, for forty different ones; then the table of all of them is made.
- **Texts that relate tables, or are looked for** (2026-12-28, G927, `preview_eval_rel_texts.rs`, `preview_store_sought.rs`). Where a language tells texts apart by their bytes but for the case of ASCII letters (en-US), two columns of texts in memory are related by a hash of the texts where they are, on every
  thread; a key was made of each text. The hashes of the shorter side go in a table of bits, which tells most texts that are not there; the others are shared out by hash, each share looked up in a table that a processor's cache holds. Texts of which a thousand share a place are left to their keys. Whole numbers too far from one another for a
  table of their places (identifiers of twelve digits) are related the same way. Whether each value has a key of its own is known of numbers and texts told apart as they were numbered.
- **The rows of a list** (2026-12-29, G927, `preview_eval_shownrows.rs`, `preview_eval_batch_shown.rs`). `TOPN(100, SELECTCOLUMNS(Scenes, …), [bytes], DESC, [scene], ASC)` of a table just imported gives no code to anything it shows. The first key, a column of numbers, is put in order as
  its rows were read; a later key and the columns shown are read in the rows that are left, at most 1,024. A column has one spelling of the texts that only differ by the case of ASCII letters, that of the first row which has one: each text shown is looked for in the texts before it, by a hash that does not see the case.
  A culture that tells texts apart another way, a text beyond ASCII, a zero of a decimal column (which of its two signs the column has, its codes say), a filter on the table or too many rows that tie go on as before.
- **Two columns multiplied** (2026-12-29, G927, `preview_eval_batch_products.rs`). `SUMX(T, T[a] * T[b])`, and the average, the ends and the count of such products, are added up from the rows as they were read when one of the columns has no codes yet, by group and by class of members too. The product has the type of its sides: two whole numbers
  make a whole one, an amount and a number an amount, rounded for each row, two amounts a decimal number. One that its type may not hold goes to the general way, which tells the error.
- **The keys that relate tables** are made ready when a filter or a group goes through them. A question that counts rows, or whose filters are all on the facts, asks for none (`keys_kept` asked for the keys of any table of many members, filtered or not).
- **A table kept on the disk** is written once its columns are ready, in the same way, or when the session ends.

## Facts of a column (`crates/engine/src/preview_facts.rs`, `preview_eval_facts.rs`, 2026-12-28, G952)

Imported data change only when they are refreshed. What a question found of a whole column (its sum, average, median, percentiles, deviations, least and greatest number, how many values, blanks and different values) is
kept until then and answers the next one that asks the same over every row.

- **What was known before, and lost when.**

  | Known of a column | Who makes it | When it goes |
  |---|---|---|
  | Least and greatest data id of each segment and of each 64 K rows (`Packed::zones`) | the import, or the file | with the column |
  | Distinct values, whether some row is blank | the import, or the file | with the column |
  | First and last value, first values in order, ranks | the first question that orders by it | with the column |
  | Numbers by code and by row, the largest one, whether sums stay exact | the first question that adds it up | with the column, or under a memory limit |
  | Rows of each value | a median, a percentile, a filter that weighs its rows | `dax.clear_cache`, or with the column |
  | Sums and averages by group | each question | `dax.clear_cache`, an edit, the end of the session |
  | Samples: the place of a deep page, whether an expression has few values, whether columns come again together | each question, again each time | the end of the question |

- **Where a fact is.** With the data it is of (`DerivedSet::facts`): a refresh, an edit of the rows or a calculated column computed again are other data, without a fact. A Power Query step changed and applied is a refresh of its table: the facts of the other tables of the file stay (`State::leave_facts_of`). `dax.clear_cache` leaves it, as it leaves the dictionary.
  A column of the file that a memory limit let go of leaves its facts behind. At most 24 answers a column, some 1.5 KB, counted against the limit.
- **Exact.** A fact is the very value that the evaluator gave, noted once the whole evaluation ended well, its file found right; or the same made behind by the same functions. An error is no fact, nor a text (the dictionary gives it as fast, and its order is the language's).
- **Made behind.** 200 ms after the last answer, one pass over the codes of each column of numbers in memory gives its sum, average, median and counts, one column after the other, on a thread that waits while a question runs and looks for one at each piece of a column (G1118): asked for something, it stops there and begins the column again once the session rests. Not for more than a million different values, nor for a column read segment by segment.
  Nothing is made while loading, nor before the first answer.
- **Of the data alone.** Under a role, nothing is noted, and nothing given, not even over a table that the role leaves whole. A DirectQuery table has none. A filter that reaches the table, by any relationship, has the rows read.
- **Kept between sessions** in one file beside the [aggregations](#kept-between-sessions-cratesenginesrcpreview_eval_aggs_diskrs-2026-12-01), under the same variables and the same name: the identity of the data, the structure of the model, this version of BIcraft. Only for the columns of the file; not for a table given rows or
  renamed in the session. What is known of a table that Power Query loaded is in the file that keeps [its rows](#tables-kept-between-sessions-cratesenginesrcpreview_keptrs-2026-12-23-g270) (2026-12-31).
  `dax-query`, `run`, `render` and the PDF export of `bicraft-cli` write what their questions found before they end (`Session::keep_what_was_found`); they make nothing more. A question that asks for facts alone then reads no column. The file is checked whole before the answer, as for any other. Read as hostile input: a CRC-32, every count bounded, no number that is none, no count above the rows.
- **One column that tells another** (`crates/scan/src/tells.rs`, `Engine::codes_told`, `told_alone`). A table without dimensions holds an id and its name, its town: every row with one id has the same name. Asked the first time columns of one table are
  grouped together and have more combinations than a scan holds: one pass over the codes of the two, which ends at the first rows where they have nothing to do with each other. What is found, yes or no, is held with the data of the column that tells, 4 bytes a value, and goes first under a memory limit.
  The columns told are then read through the one that tells, as a dimension's are through its key: a group for each id. Without a filter each value has a row, so the combinations are listed without reading one. Not where filters leave fewer than two rows for each value, nor for a column of more values than half of the rows.
- `BICRAFT_FACTS=0` has every question read its column.
- **What each gains** (2026-12-28; models drawn after the build, plan by blocks, 4 cores; before → after, medians; the first run where said).

  | | 4 threads | 1 thread |
  |---|---:|---:|
  | An id and its name with a sum, 5 M rows, three shapes of ids | 131 to 261 → 21 to 25 ms (first run 142 to 286 → 34 to 39) | 402 to 832 → 49 to 69 |
  | The same with a town | 136 to 271 → 23 to 25 | 425 to 889 → 49 to 71 |
  | Real flights with their planes, 337,000 rows | 14.8 → 2.8 | 35.8 → 4.1 |
  | A total, an average or a median of a whole column asked again, 10 M rows | 0.4 to 333 → 0.3 to 1.2 | 0.4 to 396 → 0.3 to 0.5 |
  | A `.pbix` of 10 M rows opened again, to a first card, in the page cache | 65 to 101 → 32 to 54 | |

  Loading and the other questions are level. The first question that needs the codes of a column whose total was a fact makes them then, if the session had no rest to do it: 0.4 s once on 10 M rows, 1.1 s on one thread.

## Tables kept between sessions (`crates/engine/src/preview_kept.rs`, 2026-12-23, G270)

A project without `.pbi/cache.abf` and without BIcraft's own data snapshot gets its rows from its Power Query
queries. The rows a session loads that way are written, by a thread of their own once the visuals have them, to one
file per table of a cache folder of this user; the next session reads them back when nothing they came
from has changed.

- **What identifies the rows.** The file's name is a SHA-256 of the table's definition (queries, the queries
  and parameters they reference, columns, cultures), the evaluation's options (file root, privacy
  levels, local offset) and this build of BIcraft, version and program file. The file holds a SHA-256 of the **content** of each local file
  the query read, and for a folder of its entries' names, sizes, times, flags and contents. They are computed again
  before any row is given: a file rewritten with the same size and the same time is seen.
- **Never kept.** A query that read a connector (web, databases), the clock or random numbers, or a
  missing file; one that names a folder's `Date accessed`; a load that failed; a source modified less than
  two seconds before the load started, or during it; a table also made of a calculated partition;
  anything in server mode. A query over a database or the web cannot be known unchanged
  without asking it.
- **Only what is worth it.** The load took at least 0.5 s and three times what checking its sources and reading the
  rows back is estimated to (500 MB/s): below that the query runs again, about as fast.
- **Where, how much, how long.** `tables` in the user's own cache folder, never the project's: [What is kept on this computer](#what-is-kept-on-this-computer-cratesenginesrckept_herers-2026-12-28-g976).
- **What it holds.** The rows and the paths of the sources; no query text, parameter or credential.
- **Held as a load holds it** (2026-12-27, G904, `crates/engine/src/preview_kept_columns.rs`). Each column is in the file as it is in
  the store: the words of its segments of codes, the numbers of a column of many eight bytes each, its texts by blocks of
  65,536 with where each ends; a small dictionary, value by value with its kind. Reading back is reading bytes, then one
  pass over the codes for the zones and the sums a load makes too. The first form of the file (four bytes a row in memory, values of any kind one
  by one) is refused without an error and written again. Writing reads the compressed segments: the first session's codes
  are no longer unpacked for it.
- **Read as hostile input**: counts checked against the bytes left, a CRC-32 of the whole before any column is made, then every
  id of a segment against its dictionary and its zones, every text against where it ends. A file that does not match is
  deleted and the query runs.

**Every way into the store ends as a load does** (`ColData::into_loaded`): the rows of a project's last refresh, whole or by its
ranges, a calculated table, a calculated column, the rows of a DirectQuery source, and a loaded column whose values had to be told apart one by one (two
zeros, amounts past 3.5 billion) had one code of four bytes a row and values one by one; their codes are compressed
and their values typed as soon as they are many. A `.pbix` keeps the segments and the dictionaries of its file. `preview_held_tests.rs` compares them all.
`BICRAFT_TABLE_READ_BACK=1` has every table written and read back at once, for the tests ([ci.md](ci.md#the-tables-of-a-second-session)).

`model.refresh` is unchanged: it writes the project's data snapshot, which is read first. `model.forget_data
{cache: true}` empties the folder, as `view.kept {kind: "tables", forget: true}` does.

## What is kept on this computer (`crates/engine/src/kept_here.rs`, 2026-12-28, G976)

Four kinds of things stay between two sessions of a user. One command says, limits and removes them, `view.kept {kind, keep, forget, limit_mb}`: on the
command line, for agents, and behind File › Options › Global › Kept on this computer ([desktop.md](desktop.md)).

| `kind` | Holds | Folder | Variable |
|---|---|---|---|
| `tables` | the rows of tables loaded from local files ([above](#tables-kept-between-sessions-cratesenginesrcpreview_keptrs-2026-12-23-g270)) | `tables` | `BICRAFT_TABLE_CACHE` |
| `aggregations` | the sums and counts made for a report, and the [facts of its columns](#facts-of-a-column-cratesenginesrcpreview_factsrs-preview_eval_factsrs-2026-12-28-g952) ([above](#kept-between-sessions-cratesenginesrcpreview_eval_aggs_diskrs-2026-12-01)) | `aggregations` | `BICRAFT_AGG_CACHE` |
| `last_state` | what a window on a report last showed ([below](#the-last-state-of-a-report-cratesenginesrcpreview_lastrs-2026-12-27-g936)) | `last-state` | `BICRAFT_LAST_STATE` |
| `checked_files` | checksums of the files read whole and found right ([above](#only-the-blocks-a-query-reads-2026-12-23)) | `checked-files` | `BICRAFT_CHECKED_FILES` |

- **Where.** In the user's own cache folder: `%LOCALAPPDATA%\bicraft` on Windows, `~/Library/Caches/BIcraft` on macOS, `$XDG_CACHE_HOME/bicraft` (else
  `~/.cache/bicraft`) elsewhere. A kind's variable names another folder, or keeps nothing (`off`, `0`). On Linux and macOS the folders are made for their owner
  only (0700), the files too (0600), and a folder others may write in is not used: the user's own is closed to them first (0.15.2 made `aggregations` with the system's rights, open to the group under the mask 002) and
  what was in it goes, one a variable names stays as it is. On Windows the files take the permissions of the folder.
- **When nothing is.** Where the user turned a kind off (an empty file in the settings folder, `tables-off` and so on), which removes what there was. In a portable copy, in
  server mode, and when the folder is inside a Git repository, unless the variable names a folder; the rows of tables and the last states are never kept
  in server mode. Before 2026-12-28 a portable copy kept aggregations and checksums in its own folder, and a server its aggregations in its user's: the first are removed when a
  report is opened, the second when the user's own window is.
- **How much.** 8 GiB for the four together, or what `limit_mb` set (`kept-limit-mb` in the settings folder), or `BICRAFT_KEPT_MAX_MB`, which goes first. After each file written, what was used
  longest ago goes first, of whatever kind; reading a file is using it. A kind may have a smaller limit of its own: its variable followed by `_MAX_MB`.
  What was not used for 30 days goes too, and what a writer that stopped left, after a day.
- **It does not outlive what it came from.** A file begins with the paths of what it was made of, and goes once one of them is not there any more or is closed to this user:

  | What happens | Tables | Aggregations, last state | Checked files |
  |---|---|---|---|
  | The report or the project is renamed, moved or deleted | the rows stay while the files they were read from do | removed; made again under the new name | stays unused: checksums, no path, nothing of the content; 30 days |
  | A source of a table is renamed or deleted | removed | they are of a file's own data, not of its sources | as above |
  | The user may no longer read the file | removed | removed | as above |
  | The report is saved with other data, or its project refreshed | not concerned | not given; the sums go when those of now are written, the last state is written over | not used; written over |
  | A source has another content | not given, removed when the project is opened | not concerned | not concerned |
  | The rows of a project are removed (`model.forget_data`) | stay (`cache: true` removes them) | removed at once | not concerned |
  | A sign-in to a database is withdrawn | never kept: only rows of local files are | a file's own data stays as long as the file | not concerned |

  This is looked at once in the life of the program, by a thread nobody waits for, when a window opens a report or something is written; and by
  `model.forget_data`. A disk or a server that gives another error than "not there" or "not allowed" says nothing: the file stays. So does a drive or a share that is not there: what was
  made of its files stays, and is used again once it is back.

## The last state of a report (`crates/engine/src/preview_last.rs`, 2026-12-27, G936)

A window on a report (the desktop app, `bicraft-cli view`) opens on what the report last showed, while its data loads. The rows each
visual was given are kept in this user's cache folder with the reader's page, slicers and filters; the next session gives them to its first
snapshots, then evaluates every visual as before and replaces what was kept.

- **What is kept.** The answers of the visuals of the pages seen, and their measure-bound texts and colours, as the session has them
  in memory: nothing is evaluated to be kept. They are those of the state the next opening is in (page, slicers, filter cards:
  `Session::kept_state`), so without the selections, drills and sorts, which end with the visit.
  The first item of a slicer that must have one (single select, none saved) is kept too: the first snapshot takes it instead of
  waiting for its column, and the next one finds it again in the rows.
- **When.** Two seconds after the last request in the app, 0.3 s in `bicraft-cli view` (what a program ended by force had shown before that is
  lost), when a drillthrough leaves for another report, after the file was read again, and when the document is closed (Ctrl+C for `bicraft-cli view`); the file is written by a thread of its own, only when something changed since the last
  one. Nothing is kept while the model or the report has edits not saved.
- **Where, how much, how long.** One file for each report, `last-state` in the user's own cache folder: [What is kept on this computer](#what-is-kept-on-this-computer-cratesenginesrckept_herers-2026-12-28-g976). At most 8 MiB of text for a report,
  compressed, the page shown first. Never in the report: a file saved is the same byte for byte. The file begins with the paths of the report and of its data (2026-12-28).
- **What makes an answer the same** (its key, a SHA-256): the size and the CRC-32 of the `DataModel`, or the size, the times and the system's own mark of a project's
  data files; the model, whole; the report's theme, settings and own measures; the visual, its filters and the slicers that reach it; the languages; the version and the program file of BIcraft; and the day, here and at UTC,
  when the visual or a filter around it reads it (`TODAY()`, a relative date), by itself or through a measure.
- **What is never kept nor given.** Answers under View as (a report never opens under it, so that no opening could show them); those of a model with a DirectQuery or Dual table, of a project whose rows come from its queries, or of rows
  edited or loaded in the session; a visual that reads `NOW()`, a random number or who the user is; an error; the minute of a relative time. Nothing in server mode. A
  report whose source must be read again shows nothing of before: how old its values are could be said, not whether they still hold.
- **Who sees them.** Only a snapshot that asks for them (`SnapshotLimits::last_state`), which a window sets. Commands, renders, exports and the MCP tools
  compute what they give. A visual that shows a kept answer has `data.kept`, one that shows kept bound values `bound_kept`
  ([view-snapshot.md](view-snapshot.md)), and both count as still waiting for their data.
- **A damaged file.** An answer is kept only once the whole file was read and found right, `BICRAFT_CHECK_LATER` or not: the page is written at once, the values known then when the check ends well, without another request (G985). A window that closes
  takes part in the check; the app and the viewer wait a second at the most, and past it the values of the last visit alone are missing. If the file is damaged since, its kept answers are shown until the check
  of this opening ends; every visual then gives the error, and the others kept are dropped with the first one.
- **Hostile input.** The file has a SHA-256 of its content; it is read up to 9 MiB, inflated up to 16, and one that does not match is removed.

### From the opening to the first page (2026-12-27)

Milliseconds from the start of the process to the first page whole, with figures, in the window of the app (`BICRAFT_TIMINGS`). Linux, 4 cores, software OpenGL under a virtual screen, 1,400 points wide, the file out of the page
cache at each opening, medians of 3; both builds without link-time optimization. Models of `engine-bench unseen`, seed 177514, drawn after the first build; a page of a slicer, a card, two charts and a table of the rows of a column of many
values. `flights` is a public set (337,000 rows).

| File | First opening, before | After | Second opening, before | After | the same, every visual evaluated |
|---|---:|---:|---:|---:|---:|
| ledger, 10,000 rows | 154 | 148 | 111 | 109 | 109 |
| flights, 337,000 rows | 200 | 191 | 145 | 139 | 139 |
| ledger, 1 M rows | 265 | 278 | 267 | **128** | 304 |
| sensors, 1 M | 713 | 677 | 697 | **121** | 679 |
| claims, 1 M | 799 | 855 | 801 | **123** | 793 |
| ledger, 10 M | 519 | 486 | 496 | **122** | 521 |
| sensors, 10 M | 3,136 | 2,988 | 3,110 | **140** | 3,026 |
| claims, 10 M | 8,322 | 8,703 | 8,548 | **134** | 8,875 |

- **The steps** of a second opening (claims, 10 M rows, a file of 408 MB): the package 1 ms, the metadata and the model 26, the last state read 1, the page described and sent 5 (41 ms after the start of the process); the window and its graphics device, 74; the picture
  of the page, 111; shown at 134. Behind: the file checked whole at 273 ms with the card, the slicer and a chart evaluated by 413, the table at 8,774 (8.4 s: one text for each row). Before, the page was shown at the same moment without a figure, and whole after the table.
- **A first opening** costs the same: five runs by turns on claims, 1 M rows, gave 747 to 899 ms before (median 768) and 772 to 863 after (797). The difference is in the time of the table's evaluation, which did not change; that it comes from
  one more frame, "Loading…", drawn by the processor here, is likely and was not proved.
- **Memory**: the same peak within a few per cent (claims, 10 M: 1,851 and 1,853 MB). **What is kept**: 9 to 29 KB a report.
- Under some 300,000 rows nothing is gained: the values are there before the window.

**A report read without another click** (2026-12-28, G985): opened, left alone, the program ended by force some seconds later, then opened again. Same measure, the file in the page cache, a model of one table made for this (a slicer, two cards, a chart
of distinct counts and a table of 200,003 texts on one page), medians:

| Rows | First opening | Next one, as when no value was kept | Next one, with the values kept |
|---|---:|---:|---:|
| 1 M (7 runs) | 924 | 846 | **232** |
| 5 M (5 runs) | 1,076 | 1,086 | **242** |

The second column is an opening after the file kept was removed: what this case cost before, but for the page. Every visual is computed again behind, whole after about the time of the second column.

## Column-store techniques (2026-11-19)

Five well-known column-store techniques were tried on BIcraft's kernels. Each was measured before and after on
`groups_micro` (`cargo test --release -p bicraft-scan groups_micro -- --ignored --nocapture`,
10 M rows, 1 M customers, 20 threads) and kept only when measurably faster. **Measured** on a
shared machine (other builds running, CPU near 100 %): medians of interleaved A/B rounds of the
same test binaries; run-to-run noise is about ±15 %. The 100 M tier and the full engine bench
were not run under that load.

- **Radix buffers reused (kept).** A radix-partitioned
  scan (`scan_groups_in`) routed every selected row at once into per-partition vectors grown by
  doubling: up to 8 bytes per row (800 MB at 100 M rows), faulted in and copied as they grew. It
  now routes by windows of at most 128 MiB (about 8 Mi rows; `ROUTED_DEFAULT_BYTES`), each
  partition's vector first sized for an even share of a worker's rows (plus a quarter), and the
  buffers of one window are cleared and reused by the next. The result does not change (the
  sinks are order-insensitive, as with the windows of `max_routed`), and the routed memory of a
  scan is bounded whatever the rows. Measured, integer sums by 1 M customers at 10 M rows:
  107 → 66 ms (median of 3 rounds; ×1.6 faster).
- **Parallel merge of the workers' states (dropped).** Tried: below the 8 MiB radix limit, the workers' states
  merged by ranges of groups on the pool, each range folded in worker order (the same bits for
  double sums, checked by a test over every sink). Measured, counts by 100 k groups: 9.8 →
  10.0 ms; by 900 k groups: 90 → 110 ms (medians of 3 interleaved rounds, within the noise, no
  gain). The merge is not where the time goes: `threads_for` already gives a large per-worker
  state few workers (two at 900 k groups over 10 M rows), so there are few states to merge.
  Giving those scans every worker once the merge is parallel was slower too (900 k groups:
  48 → 60 ms, 3 rounds): 20 states of 7 MiB do not stay in cache. Reverted.
- **Skipping without the 65,536-id cap, and zone maps (kept).** Segment skipping tested "no allowed id in
  the segment's id range" by walking the range, so it was off for ranges of 65,536 ids or more
  (a key column such as `ClientKey`). A plan now packs the allowed-id table into bits with the
  allowed ids before each word (a prefix sum): the test is constant-time whatever the range.
  And `Packed::new` computes, in the pass that already reads each segment for its statistics, a
  **zone map**: the lowest and highest data id of each 64 Ki rows of a segment (`ZONE_ROWS`, one
  morsel); a block in a zone that no allowed id reaches is skipped like a dead segment (columns
  read on demand have no zone map: segment skipping only). Results are unchanged (a zone is
  skipped only when none of its ids is allowed; the zone bounds are checked against the rows
  in `zone_maps_skip_exactly_whatever_the_id_range`). Measured, 10 M rows, 3 rounds: one store
  of a fact sorted by quantity then store in each 1 Mi-row segment, 1.30 → 1.08 ms (×1.2
  faster); a range of 1 % of the customers on a fact in customer order (segments of 100 k ids),
  2.08 → 1.42 ms (×1.5 faster); the two-predicate case unchanged (3.6 ms). Nothing changes on
  data whose ids are spread over every zone, which is the standard bench (rows in random order;
  the bench was not rerun).
- **Predicate order and early exit (kept).** The most selective condition is read first, and the other columns only for the rows
  left.
  `Plan::new` now orders the predicates by the fraction of the column's codes they allow (fewest
  first; the exact rows per code are not kept, since `clear_cache` drops them), and
  `Plan::block` first makes the checks that read no codes (dead segment or zone, a block
  inside one RLE run), then unpacks the remaining predicates one at a time and stops at the
  first one after which no row of the block is left. Results are unchanged
  (`predicates_in_any_order_select_the_same_rows`). Measured, 10 M rows, 3 interleaved rounds:
  a 90 % predicate then a 10 % one on columns in runs, rows sorted, 2.07 → 0.88 ms (median,
  ×2.3 faster; rounds 2.07/2.75/1.28 → 1.14/0.70/0.88 ms); the unsorted cases (counts by
  store, with a mask) within the noise (5.2 → 6.0 ms and 5.5 → 5.2 ms).
- **Parallel top-k with a threshold (kept).** Each thread keeps the best rows seen so
  far and skips a row worse than the worst of them. Profiled first: Q17 warm (`TOPN 501` over 1 M customers,
  10 M rows) spent about 15 ms of 40 ms in the selection: reading the first key into a typed
  array (8 ms) and the candidate bound, a copy of the million values and one selection over
  them (8 ms); the grouped scan took most of the rest. Now a key of at least 256 Ki rows is
  read by shares on the scan threads (`TopKey::read`, one share per thread, at least 128 Ki
  rows each), and `bound` keeps the `n` best values of each share in a buffer of at most
  `2n` (the `n`-th of the buffer rejects the others with one comparison), takes the `n`-th
  of what the shares kept, then lists each share's positions not after it, in position order;
  a worker that fails has its share computed again on the calling thread. Results are
  unchanged (`topn_bound_on_threads_matches_one_full_selection` against one full selection on
  1 to 64 threads, `topn_long_key_read_by_shares_is_the_whole_key`, and the existing TOPN
  tests). Measured, 10 M rows, 3 interleaved rounds of 3 warm runs: the candidate bound 8.2 →
  2.4 ms (×3.4 faster), the key read 7.9 → 6.3 ms, the selection 15.2 → 9.1 ms (×1.7 faster),
  Q17 warm 44.1 → 35.2 ms (median, ×1.25 faster; rounds 44.1/55.0/39.0 → 33.3/44.2/35.2 ms).
  The 100 M tier was not run (the machine was shared).

## One group per customer (2026-12-10, G31)

Q17 (`TOPN 501` over one group per customer, 1 M customers at 10 M rows) was profiled with phase
timers on the 10 M-row star of `storage_micro`: cold 122 ms = the grouped scan 83 ms, one value
per group built and filtered 22–28 ms, the first key read 7–8 ms, its bound 3 ms, dropping the
values 3 ms; warm 37 ms, almost all of it the values and the key (the scan is kept). Building the
reply's 501 rows took 0.3–0.5 ms. Two changes:

- **The top-k reads the scans** (`preview_eval_topn.rs`, "Requests" above): no value, kept list
  or key array of a million entries; two passes over the groups' sums and counts. The key's
  shares run on the scans' worker pool instead of threads started for each read
  (`on_shares`, which `TopKey::read` and the bound use too).
- **Sums of a value-encoded column by many groups** (`scan_groups_ids_within`, `IdSums`): over
  65,536 groups a sum went through the radix-partitioned scan with the column's codes, each row
  looking its data id up in the id → code table, then its code in a table of values. Such a
  column's value is an affine function of its data id, so the partitions
  now receive the data ids as they are unpacked and sum them with their counts; the value is
  `a × count + b × sum` per group, exactly the sum the codes gave. Ranges of groups under a
  memory cap keep the codes. Replaced on 2026-12-23 by "Grouped sums" above, "Many groups".

Tests: `topn_by_customer_read_from_the_scans_matches_the_generic_evaluator` (2,000 customers,
shares forced small, ties at the boundary, Currency and whole-number sums, averages, row counts,
customers a filter leaves blank, two grouping columns, clean and dirty data) and
`id_sums_by_many_groups_match_a_naive_loop` (400,000 and 1,000 groups, routed in windows or at
once, blank ids, a filter). Measured at 10 M rows (indicative, 3 rounds): Q17 warm 26.9 → 9.4 ms,
cold 87.3 → 69.9 ms ([benchmarks-log.md](../history/benchmarks-log.md#one-group-per-customer-2026-12-10)).

## Sums of doubles (`crates/scan/src/exact.rs`, `reals.rs`, 2026-12-24, G772)

Added one after another, doubles lose a little at each addition, and what they lose depends on the order: a sum
could change in its last digit with the grouping it was read from (G493), so each path had to add
in one order, on one thread. **The rule is now one: a sum of doubles is the double nearest to the
exact sum** (the even one of two as near), with no sign when it is zero. It holds for `SUM`, `AVERAGE`, the
deviations and variances, `SUMX`, `AVERAGEX` and the visuals' own aggregations, in the general evaluator
as in the scans, so any path, order, grouping and number of threads give the same bits.

- **One value at a time** (`RealSum`): 128 bits placed around the first value, checked at each addition; what does
  not fit goes to an accumulator as wide as doubles are (2,240 bits in digits of 32, whose carries wait), after U. W.
  Kulisch's and R. M. Neal's ("Fast exact summation using small and large superaccumulators", 2015).
- **A block at a time** (`RealSum::add_all`, `Grid::block_sum`): adding and taking away a large number rounds a value to a
  multiple of a power of two and gives the rest without an error (T. J. Dekker, 1971; S. M. Rump, T. Ogita, S. Oishi,
  "Accurate floating-point summation", 2008). Cut so in parts of 45 bits, 129 values a lane add up without rounding,
  sixteen lanes at a time. Two parts hold any values within 2^38 of each other; a block with others falls back on the first way.
- **A column** (`RealValues`) has a `Grid`: the last bit any of its values has, and the largest one's first. When the sum of all
  its rows holds in 128 bits, the scan adds whole numbers: `Acc::Real` is as exact as the sums of whole numbers, so its
  groups fold into subtotals, running totals and periods as theirs do. By group, a value is cut in one or two whole numbers of 64
  bits as it is added (in four places in turn for up to 256 groups, since rows that follow each other are often of one group and a sum waits for the one before), and the words are emptied into 128 bits before one can be full (when the rows of the scan cannot fill them, a group takes 24 bytes on each thread and none of 128 bits). A sum and an average of one column
  under the same filters read one scan.
- **Values by row.** A column of over 65,536 values, more than one for 32 rows, is read as one number for each row, in
  the order of the rows, not through its codes and a table no cache holds. It is made by the first sum, takes 8 bytes a
  row beside the column, counts in the memory limit and goes first when room is needed; without room, the
  table by code is read.
- **By row for the questions that come back (2026-12-28, G1002).** A column of 262,144 values or more with over 32 rows for each has a table by code that no core's own cache holds. The first question reads it so; the next ones
  have one number a row (`RealValues::beside`, `Engine::reals_by_row`). Where every value is the double nearest to a whole number of tenths, hundredths … millionths, checked once over the values, a row
  takes four bytes: that whole number, divided when it is read, which gives the same bits. These take no longer to make than the rows to add up by code, so the second question makes them. Others take eight bytes a row
  and what they spare some four questions to make: the fourth makes them. They are made only where the memory has room, and are the first thing of a column let go of when it has none left.
- **Few values by few groups** (up to 262,144 pairs, which a core's second cache holds, and one for 6 rows on each thread; in one group, a
  value for 64 rows): the rows of each value are counted, then each value
  is multiplied by its rows, exactly.
- **A row expression** (`SUMX(Sales, Sales[Price] * 1.5)`) reads such a column by row too, of whole numbers under 2^52 as of decimal ones (`Source::Rows`, `preview_eval_blocks.rs`): each query
  made the table of its values again. The values of one cell are added in lanes, those of up to 2,048 cells by each task, a block of
  1,024 rows at a time for up to 64 (`cut_by_cell`).
- **Tried and left out** (2026-12-27): each value of a column of few held as the whole multiple of the grid's unit it is, in one word of 64 bits, so that a row costs one look-up and one addition. In one group and in 4, 10, 40 and
  1,000, of 1,000 and 9,000 values, with a filter or without, it is level with counting the rows of each value or cutting it in two (0.6 to 4 ns a row, within the noise of the runs).
- **Many groups** (over 8 MiB of sums) are shared between the threads by their number as other sums are, unless there are
  nearly as many as rows: numbers read by row are then added by one worker.
- **Deviations and variances** of a column whose values would be listed ([rows per value](#rows-per-value-cratesscansrccountsrs-preview_eval_foundrs-2026-12-24-g490)) take
  two scans of its rows, the average of each group then the squares of what is left (`Engine::squares`), where each cell reads one group. Cells that
  add up several groups keep the lists.
- **Too far apart** (1e300 beside 1e-300, an infinity, a NaN): the rows of each value in every group are listed, and each value is added
  as many times as it has rows, exactly.
- **Not the same as adding in the order of the rows**: `SUMX({1E16, 1, -1E16}, [Value])` is 1, where it was 0. What
  Microsoft's engine gives in such a case was not asked; on the recorded answers of the DAX oracle nothing changes.

Tests: `exact_tests.rs` (every way against sums of 2,240 bits, on values of nine kinds), `reals_tests.rs` (groups, filters, ranges,
threads), and the random comparisons with the general evaluator, which now ask for equal bits.

### Deviations (`crates/scan/src/moments.rs`, 2026-12-29, G1122)

`STDEV.P`, `STDEV.S`, `VAR.P` and `VAR.S` are made of three numbers for each group, none of which has an error: how many values, their sum
and the sum of their squares. `n Σx² − (Σx)²` is then a whole number of units: it is rounded once, and divided. A running sum of squares in
doubles would lose the leading digits where the mean is large beside the spread; this one loses none.

- **The scan.** A value is cut in two halves of at most 46 bits on the grid of its column, as its sums do, and the three products of the halves
  are added in 128 bits: any column whose values are within 92 bits of one another. Many groups are
  shared between the threads by ranges.
- **Few values** (a histogram in a cache, [above](#rows-per-value-cratesscansrccountsrs-preview_eval_foundrs-2026-12-24-g490)): the rows of each value are counted, once for a deviation and a median beside it, and the three numbers made of them.
- **Groups add up** (`Acc::Moments`): a total, a running one, a coarser grouping, the members a bridge leads to. The four functions read one state.
- **Amounts** are taken in their units of a ten-thousandth, `VAR` of them too. `STDEV.S` of one amount is an error, as in Power BI Desktop (G988).
- **The values of a histogram**, each with its rows, are cut in the same halves, whose products add up in 128 bits for up to 2^34 rows (2026-12-30): 192,000 values of over 64 bits took 4.4 ms, and 2.0 so. A value that no row has is added no times, for to tell it apart costs more: 80,000 places, half of them empty, take 0.64 to 0.75 ms for 1.05.
- **Past 92 bits** the same three numbers are added in as many bits as doubles span (`variance_of`, and `variances` on every thread). The
  evaluator without the storage engine, the iterators (`STDEVX.P`…) and the visuals' own aggregations use that function, so every way gives the same bits.
- **An expression** (`STDEVX.P(T, T[a] * 1.1)`) has its numbers made by blocks, then the same scan; a column alone (`STDEVX.P(T, T[a])`) is that column's deviation.
- **What changed in the answers.** They were the exact sum of the squares of `x − mean`, each rounded, and the mean too; an iterator added them in the order of the rows. They may differ from the ones before in
  their last digits, and are the closer ones.

## Edges of the fast paths (2026-12-23)

Each fast path asks something of the data or of the query: a type, few distinct values, a number of
groups, a filter on one column. Where a query stops meeting it, the evaluator takes another way, and
when that way costs several times more, one more column or one more value makes a visual slow or
refused. This part lists what each path asks for, what was found by changing one thing at a time, and
what replaced the limits that came from one star of sales.

### What each path asks for

| Path | Asks for | Past it |
|---|---|---|
| Grouped scan of an aggregation over the cells (`vector_agg`) | each grouping column reached by one path of many-to-one relationships | the combinations the rows hold are numbered (below); an unreached or ambiguous column: the cells one by one |
| Listing the cells | their crossing, up to 50 M in a query, 20,000 in a visual (5 M when every value is computed at once) | the combinations the rows hold, when every value is blank without a row |
| A cell's aggregation, shared with the others (`aggregate_storage`) | filters that are one code, or codes of a column of 8,192 values, or of one with 8 rows of the table for each value once the filters differ | a scan per different filter |
| Composite measures over the cells (`preview_eval_cells.rs`) | operators and functions it knows, two cells | the cells one by one, on the scans they share |
| Sums of products (`preview_eval_linear.rs`) | `+`, `-`, `*` over whole numbers and Currency, at most 8 terms of 8 columns, under 2^52 units | once per combination of values, or by blocks |
| Body once per combination of the values it reads (`preview_eval_iterx.rs`) | at most a combination per 128 rows, at least 2,048 | by blocks |
| Body by blocks of rows (`preview_eval_blocks.rs`) | numbers and dates, the functions listed there; any other function over one column of at most 65,536 values | once per combination up to 4 M, then row by row |
| Condition of a `FILTER` over a fact (`preview_eval_factrows.rs`) | reads the row alone, or a value of the cell compared with it; no blank row in the table | the rows listed for each cell |
| Ranks within groups (`preview_eval_arranged.rs`) | a relation that is a variable, or `ALL`, `ALLSELECTED` and tables over them; clauses of its columns, of measures and of constants | the relation sorted for each filter context, or for each row |
| Ranks without a window function (`preview_eval_among.rs`) | a variable that holds a table, equalities with columns of the row, one comparison of numbers | the table read for each row |
| Rows beside a value of their group (`preview_eval_within.rs`) | each cell reads rows of its own, a column of many values | the groups of the cells and values in order |
| Members without a row (`preview_eval_absent.rs`) | a many-to-one relationship by a unique key, filters that read no member | the members one by one from a grouped scan |
| Members folded by cell (`preview_eval_percell.rs`) | the values of columns, one aggregation, conditions on it with a value the same in every cell | the members listed for each cell (next line) |
| Tables iterated in the cells (`preview_eval_over.rs`) | values of one or several columns, no variable of the cell, no `ALLSELECTED` in the expression | the cells one by one |
| Sums by date hold those by month (`preview_eval_refold.rs`) | a kept scan of at most a group per 2 rows | a scan |
| First rows of a grouping (`quick_top`) | sums, averages and row counts, one of them as the first key | the values built, then the top |
| First rows of a `SUMMARIZE` (`grouping_top`) | a model table without a blank row, columns reached by one path, measures of one aggregation added | every row read as values |
| Histogram per group (`MEDIAN`, percentiles, deviations) | 4 Mi places, that a cache holds or most of them used | lists of the values met |
| Aggregations derived from the report | a grain the report shows, exact on it | the fact |

Conditions made of measures, functions of several columns and running distinct counts go by blocks too since the
same day ([rows by blocks](#row-expressions-by-blocks-preview_eval_blocksrs-2026-12-23-g234), G239).

### Groupings by the combinations the rows hold (`preview_eval_numbered.rs`, `preview_eval_held.rs`)

A grouped scan had a group for every combination its columns could make, and a grouping of several
tables crossed their values. Both follow the columns' dictionaries, not the facts: 100,000 customers
by the 2,000 cities they live in are 200 million groups for 100,000 customers, and 100,000 customers
by 2,000 products 200 million combinations for a million sales. Past 2^26 groups, or 512 MiB of
states, the cells were evaluated one by one, a scan each; past 50 million combinations the query
was refused. A table with a customer and the customer's city, or a customer and a product, met one
or the other at a million rows.

- **A key per column of the table** (`one_key_each`). Grouping columns read through one column of
  the scanned table (the customer and the city, both by the customer's key) are one key, whose codes
  are the combinations that column's values make. They are read off its dictionary; no row is read.
  Since 2026-12-24 (G722) it is also done below those limits, when there may be more than 16,384 groups and one for
  four rows, and it leaves eight times fewer: 9,000 people by 70 teams were 1.1 million groups.
- **The combinations rows hold** (`scan::Combined`). When the keys still make more than a group per
  row (4 while there are at most 524,288, whose counts a core's own cache holds; and more than 65,536), or more than a scan holds, the combinations of the rows the filters
  leave are listed, in the order of the first rows that hold them, and each row gets the
  number of its combination ([how](#groups-counted-while-they-are-told-apart-cratesscansrcfirstsrs-2026-12-28-g980)). These numbers are a column of codes like any other: every kernel groups
  by it as it is, so every aggregation gives the value it gave. Combinations past what 64 bits
  number are listed in steps, the number of the first columns' combination being the next step's
  first column. So are the combinations of one table's columns when each is looked for in a list (`Numbered::of_list`,
  2026-12-25, G694): town, name and birth date of a million members, which two numbers of 32 bits do not hold, ended the query.
- **Kept.** The numbers, and the lists of 4,096 combinations or more or made from 65,536 rows or more, stay with the grouped scans between
  queries, under the columns, the filters and the relationships they were made for (`Store::numbered`,
  `Store::listed`), and take at most half of the same 2 GiB. The numbers belong to rows, not to a column's
  codes: what is read off the codes instead of the rows, a kept total folded into another grouping or an
  aggregation of the report, is not asked for them (`Lut::numbers_rows`).
- **`TOPN` over `SUMMARIZE(…)` and over `ADDCOLUMNS(SUMMARIZE(…), measures)`** reads these combinations, each
  measure of one aggregation is a scan grouped by them, and only the rows kept are built.
- **Everything that reads a grouped scan** asks it for the group of a combination of codes
  (`Entry::group`) or the codes of a group (`Entry::codes`): plain aggregations, composite measures,
  sums folded over the dates of a period, sums of products, row iterators.
- **The crossing** (`held_combos`). `SUMMARIZECOLUMNS` keeps the combinations with a value. When each
  of its values is blank where its tables show no row (`rows_behind`), only the combinations that
  some row of those tables holds are listed, in the order the crossing gives them. That is known by
  evaluating the expression with its aggregations blank and the evaluator's own operators: a sum, a
  ratio, a sum under `IF`, an iterator over a fact are; `[Sales] + 0`, a value that reads a dimension
  and last year's value, which has other rows, are not, and the grouping is crossed as before. It is
  crossed too when that costs less: at most a combination per row the filters leave, or 32,768.
  An evaluation error in a combination that no row holds is not met any more (a constant that
  overflows Currency in a branch, for instance).

#### Tables by several columns of many values, on every thread (2026-12-25, G810)

What each thread did for a row, or one thread did for all, where columns have many values:

- **Combinations past two numbers of 32 bits.** `Combined` read the columns as two such numbers; three columns of 100,000,
  2.5 million and 30,000 values fit in 64 bits and not in those, and one thread then put a small list for each
  combination in a map. A third number is read between them. Past 64 bits, the list of a table's combinations is made by steps too
  (`Numbered::of_rows`). No list is made row by row any more.
- **Sums of a column with nearly as many values as rows** (`scan::ByValue`). Each row of a sum looked for its value in a table that no
  cache holds. The numbers are written once in the order of the rows, each less the smallest one, in as few bits as hold them, and summed as a
  value-encoded column is. For whole numbers and Currency within 32 bits, columns of over 131,072 values with at most 32 rows for each (any column of a table of 65,536 to 1,048,576 rows, whose codes are not compressed, since 2026-12-28), up to 16,384 groups or,
  beyond, as many as a group takes rows before its word is emptied, and when the memory has room: at most 4 bytes a row, kept with the column (`dax.clear_cache` keeps it, as decoded columns). A deviation of Currency
  adds up its squares by row too, from the average of these sums: the same bits, both sums being exact.
- **A distinct count over rows in the order of its groups** (`marked_apart`). Sales by month, in the order of their dates: each worker takes rows
  that follow one another and holds the bitmaps of the groups it meets, a few of them. Writing each row's bit to its part first made two threads as slow
  as one. Blocks spread over each share tell first whether it meets few groups.
- **Values whose ids lie far apart** have their places looked for once, on every thread, before the first scan that reads most of them; a scan looked for
  each row's again (`Values::ready`).
- **Keys of a many-to-many relationship** (`added_by_key`). A respondent's town, age band and panels are all read through one key of the facts: when the filters leave eight rows
  or more for each of its values, told by the first sixteenth of the table, the rows are added up by that key, and each sum to the cells it leads to, instead of each row.
  With fewer, the sums of every key cost more than they save (2026-12-26: at four rows of the table a value, whatever the filters, up to 1.2 times the time under a filter).
- **The next names are tried** (`first_tried`): when the first names of an order have too few rows, the names after them, ordered already, are tried
  up to three times more before the rows of every name are counted.
- **Ranges under a slicer of another table** are compared with the column's values a block at a time, as they were without any filter.
- **A slicer's first choice** (`Engine::first_choice`). In a visual with grouping columns, a measure with a `CALCULATE` had its sums made by every value of the slicer's column, for
  the next choice to read. The first choice met, of a quarter of the values or fewer, is now a filter of the scan; another one makes those sums, as before. A
  card keeps its own rule (`preview_eval_onecell.rs`).
- **The rows a condition keeps** are put together once and by every thread, where each cell that asked whether they were few did it again (`few_rows_known`).

#### Groups counted while they are told apart (`crates/scan/src/firsts.rs`, 2026-12-28, G980)

An id and a number make nearly as many groups as there are rows. They were told apart by sorting the rows by both, their first rows looked for by a second scan, the list put in that
order by a second sort; the count then sorted the rows again, read them by the numbers made, and looked each group of the list up among them. Now:

- **The rows are dealt once**, by a hash of what they hold together (8 bytes) and with their place in their morsel (2 bytes), to parts of some 16,384 rows, whose groups a core's own
  cache holds. A part's rows stay in their order, so the first one met of a group is its first row. A filter's rows are counted before they are dealt: a few make one part.
- **A number is a count of first rows.** Each group sets a bit for its first row; its number is how many bits are before. What a group holds and its rows are put at its number: nothing is sorted, and no row is read twice. How many rows each
  group has is known from the first pass, and `COUNTROWS` reads it. The list and the scans share the numbers (`Engine::combos_numbered`), so no group is looked up.
- **The first groups of a `TOPN`** are the only ones made (`scan::firsts`): a part is counted, or added up, as its groups are met, and gives those that are not past the last one wanted among the parts done, by the value and then
  by the next key where it is a column of the grouping (not of more than 4,096 texts, whose order costs more than the ties). Whole numbers and Currency are added in 64 bits, which hold the sum of all the rows; doubles as doubles where a group has
  one or two, whose sum is then the nearest double, and without an error (`CellSums`) where it has more. The other values shown are read by a second pass for these groups alone.

#### Every group in one reading (`crates/scan/src/every.rs`, 2026-12-29, G1072)

A question that needs every group (a table of all of them, the largest sum among them, how many are over a limit) listed the groups, numbered the rows by them, then added the rows up by these numbers, once for each aggregation. Now:

- **The rows are dealt once with all the numbers they bring** (8 bytes each), to the same parts as above. A part numbers its groups as they are met, then adds up one column of numbers after the other, all in a core's own cache.
- **What is asked of a group is said at once**, by whoever asks: a fold (`MAXX`, `SUMX`, `COUNTROWS(FILTER(…))`) keeps a state for each task and writes no group; a condition on the group's own values leaves it out before it is written.
- **The groups that are written need no sort and no number for each row.** Those of a part follow one another as their first rows do, so those whose first rows are in one morsel (65,536 rows) are found at once in each part, and are put in the order of these rows inside a core's own cache.
- **Codes last.** A column of many values is told apart by its data ids; the code of one is looked up for the groups written, a column after the other, and not at all for a fold that does not read it. This look-up in a table that no cache holds is
  what a table of ten million groups spends most on after the page faults of the answer itself.
- Whole numbers and Currency are added in 64 bits, doubles without an error past two of them, as for the first groups. The answer has the same bits on any number of threads.
- **When** (2026-12-30, joined on 0.16.1). There are more groups possible than rows, or than 524,288, and at least one for four rows; elsewhere a scan has a place for each group. The first groups *by a value* are looked for in this reading before any bound of what a member may hold
  ([batch-evaluation.md](batch-evaluation.md#the-first-rows-of-many-groups)), which reads every row first in any case; by a column of the grouping, its first values come first. A scan that this reading does not replace (a distinct count, a median) keeps a group for every combination up to four a row.
- **Numbers in the order of the codes** are kept for columns that could make at most eight combinations a row (`Combined::numbered`): a bit for each tells those the rows meet, without a sort. A dimension's column beside one of the facts is mostly there; its cells follow its members, and each reading of a group beside the last one. Elsewhere the numbers follow the first rows.

#### Columns of one dimension (`preview_eval_fused.rs`, G580)

A cell evaluated alone reads one group of a scan shared by the cells, grouped by the columns its filters are on.
The country, the region and the town of 23,000 places together have more combinations than a scan holds. The
columns read through one column of the table, or all of them through the table's own key, are numbered as one by
the combinations its values lead to, once for all the cells (`Engine::fusion`). A whole grouping does the same
with the numbers above. The scan by these keys may itself number the combinations its rows hold: a cell asks the
scan for the group of its codes (`Entry::group`), it does not work the place out.

#### Combinations counted (`preview_eval_combined.rs`, G580)

`COUNTROWS(SUMMARIZE(T, T[a], D[b]))` counts the combinations of values the rows of each cell hold, `D` being `T` or a
table it is related to (`Engine::combinations`, 2026-12-24, G758). One scan of the rows, grouped by the cells' filters, serves
every cell; how it counts follows the numbers met:

- **Few places** (groups × combinations the columns could make, 4,096 at most): the rows of each place, which reads runs whole.
- **Bitmaps** of at most 4 bytes a row: a bit for every combination, per group, marked as a distinct count's are.
- **The rows' own combinations** otherwise (`combination_counts`, `crates/scan/src/tuples.rs`): each row's group and
  combination as one number of 64 bits, routed by its hash to one of 16 to 1,024 parts; a task counts the new ones of a part in a table
  of its own. Its cost follows the rows kept, not the groups nor the values.
  A column whose data ids each hold a value of their own is read by its ids, without a table of its codes; whole numbers far
  apart are not even numbered.

`COUNTROWS(VALUES(T[c]))` is the cells' distinct count, and one more where `T` has a virtual blank row that the cell's filters leave
and no row of the cell is blank there (`Engine::count_values`). `SUMMARIZE(T, …)` never counts that row.

A column that a cell holds one value of, or that another column of the list tells (an attribute beside its key), is left out.
The other paths remain where the numbers do not fit in 64 bits or in the memory left.

#### One scan for every family (`preview_eval_families.rs`, G722)

A product's rank in its family (`RANKX(ALL(Product[Name]), [Sales])` with the family on the rows) asks the sales of every
product under one family after another, a scan of the facts for each. When a grouping is asked a second time under
another value of the same column, the facts are grouped by that column too, once, and each family's groups are read
off that scan (`Engine::of_a_family`); from the first family on when that scan is kept already, as the visual's own
values are. Sums, averages and row counts; the filter on one value has to be on a column the facts reach by one path.
Where the scan by both could make more than four groups a row (and 16,384), those the rows hold have to be numbered
first: it waits for a ninth value then, and for a grouping of at most one group for 32 rows. A group holds the same
rows either way, but the last bit of a sum of doubles depends on the way they are added (G493): a product could be ranked
after itself. Doubles are therefore read from the scan the visual made whenever it is kept, and such a scan is made
for them only when it adds as the one under each family does (value by value, or row by row).

#### Conditions kept (G580, G490)

The codes a condition keeps of a column of 65,536 values or more (`LEFT(T[c], 3) = "abc"`) are kept with the
grouped scans, under the condition compiled, for the next cells and queries; one that reads the row's own values or
values computed from data is not. A slicer's (`FILTER(KEEPFILTERS(VALUES(T[c])), …)`) is kept too since
2026-12-24, under the filters that reach its table. They are 64 at most, take an eighth of the kept results at most,
count within the memory budget, and go with the data, the model or `dax.clear_cache`.

**Measures are followed once.** What tells whether a value needs the rows behind it (`Engine::empty`) and what a
cell's value depends on (`Engine::reads_rows_of`) keep what each measure gave: measures nested a thousand deep, each
read twice by the next, are read a thousand times and not 2^1000. A condition over the row holds at most 256 measures
written out.

### Conditions on texts, first texts, large dimensions (2026-12-24, G490)

- **Functions of a text** (`preview_eval_textof.rs`). A condition over one column made of `CONTAINSSTRING`,
  `CONTAINSSTRINGEXACT`, `SEARCH`, `FIND`, `LEFT`, `RIGHT`, `MID`, `LEN`, `UPPER`, `LOWER` or `ISBLANK` with constants
  beside the text is compiled as comparisons are. What Desktop sends for "contains" and "starts with" is
  `SEARCH("x", T[c], 1, 0)`, which went to the general evaluator, one value after the other. What is looked for is
  prepared once (its wildcards, its characters without case, width or kana), and each thread reads the texts where they
  are stored: an ASCII text is searched as its bytes, another character by character where it is stored (G770),
  positions counted in UTF-16 units; only a wildcard makes a copy of
  its units. A text looked for longer than 64 units, and an argument that is an error, are left
  to it. A function of a constant is a constant: beside a column it matches as the column stores its texts.
- **The first texts of a column** (`first_codes`, `preview_eval_ranks.rs`). The first 502 names made a sort key for each name
  that some group has, at each run. The first codes of the column in the order of `<` (eight times the rows asked
  for, 4,096 at least, 65,536 at most, with those equal to the last one) are now kept with the column, as its ranks and
  its ends are: they depend on its values alone. A grouping takes its groups along them until it has enough; when
  the filters leave too few of them it compares the values it has, as before; so it does with few groups beside the
  column's values, until it has compared as many as the column holds. Which groups stay is read from the scans, no value being built for the others (`Quicks::kept`).
- **A filter on a dimension, from the facts' keys** (`preview_eval_keyside.rs`). When the facts hold at most a key for
  8 rows of the dimension, the filters on it (and on the tables that filter it in turn) are looked up at the row of each
  key, on every thread, instead of being applied to every member, whose keys are then matched. It needs a dimension whose
  keys are one a row, filters on single columns, and columns held in memory. A look-up lands anywhere in the
  column where the usual way reads it in order: with a key for 4 rows the two took the same time, hence the 8.

### Filters on several columns together (`preview_eval_comboset.rs`, 2026-12-24, G686)

A visual that a measure filters sends the combinations it keeps: `FILTER(KEEPFILTERS(SUMMARIZECOLUMNS(User[Country],
Log[Action], "v", COUNTROWS(Log))), [v] > 1190)`. The facts are then read under these pairs ("Values kept together"). Each
row's codes were made a list and looked up in a hashed set, on one thread: most of the time of such a query.

- **A combination is a number**, its codes the digits, the columns' sizes the bases. Those kept are sorted; a combination is
  looked up in a bit for every number there can be (up to 256 for each one kept, 64 MB at most), else in a table of open
  addressing at most half full. Past 64 bits, the set of lists as before.
- **The rows are read by blocks on every thread**, each column's codes through the table by code a grouping uses
  (`Engine::group_lut`) when they lead to another table, or through the row each row leads to where that way is not the only one.
  So are the rows that hold some combinations of columns of their own table.
- **No value is made.** `SUMMARIZECOLUMNS` without subtotals gives its rows by column, the grouping columns as codes; a `FILTER`
  that reads computed columns alone compares them in place; from 64 rows on, the codes left are the filter, where each value has a
  key of its own.
- The general evaluator, without the storage engine, keeps its lists: it stays the reference.

### The first rows of a matrix (`preview_eval_subtotals.rs`, 2026-12-24, G686)

A matrix asks for the first 502 rows of `SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(…), …)`, in the order of its subtotal columns
and of its members. Every row of every level was made, then sorted.

- **A level is a plain grouping.** In the rows of one level the columns rolled up are blank and the subtotal columns constant: they
  order none before another. So the first rows of the whole are among the first of each level by the other keys, ties
  included, and a level is a `TOPN` over a `SUMMARIZECOLUMNS` of its columns: whatever makes that one faster serves the matrix. The
  selection is made again among the rows kept, the levels in their order, which decides ties as before.
- **When.** The grouping columns can make 8,192 combinations or more, and 8 for each row asked for: below, the filters of each level
  cost more than the rows. Not for a level with a filter of its own, `NONVISUAL`, a key that is no column of the rows, or a table
  already kept.

### Limits that follow the data

Several paths chose from a constant that the bench's star never met. They now compare what each way
would read:

| Choice | Before | Now |
|---|---|---|
| A set of codes of a column (a period, a slicer) becomes a grouping column of the scan the cells share | up to 8,192 codes | also up to a code per 8 rows of the facts, once 2 different sets are met (16 when the scan would have many groups) |
| Groups folded for one value (the days of a running total) | up to 16,384 | also up to a group per 8 rows |
| A filter on the rows of a small table shares a scan by its key | after 16 different ones | after 2 when that scan has at most a group per 8 rows |
| A row expression evaluated once per combination of the values it reads | up to 4 million combinations | up to a combination per 128 rows (2,048 at least); past it by blocks of rows, all the cells in one pass; where blocks cannot (a total that may pass 2^53), cell by cell when the cells are few |
| Sums of doubles by group | values whose sum over the column's rows holds in 128 bits, as multiples of the last bit of any of them (nearly all columns) | the rows of each value in every group |
| Composite measures over the cells at once | from 64 cells | from 2; below 64, by scans grouped by the filters' columns, as the cells one by one read them |
| `CALCULATE([m], T[c] = "a")` beside `"b"`, `"c"`, … over many cells | a scan per filter | one grouped by the column from the third different filter on, when it has at most a group per 8 rows |

- **A condition on several columns** of the table an iterator or `COUNTROWS` filters (`SUMX(FILTER(
  Sales, Sales[Status] = "x" && Sales[Channel] = "y"), …)`) becomes filters on those columns
  (`Engine::kept_context`) instead of a list of rows for each cell, as one on a single column was.
- **`CALCULATE(…, Sales[Status] = "x" || Sales[Channel] = "y")`**: the rows a set of pairs keeps are
  read once for the cells that share it, through a table of the pairs.
- **Counts of values.** `COUNTROWS(VALUES(T[c]))` and `COUNTROWS(DISTINCT(T[c]))` are a distinct count
  where `T` has no blank row; `COUNTROWS(SUMMARIZE(T, …))` over columns is one count of the rows by
  the cells and those columns.
- **Tables of details.** `TOPN(501, SUMMARIZE(Sales, Customer[Name], Product[Name]), Customer[Name], 1)`
  is the query of a table without a measure. Each row was read as values, then compared. The
  combinations its columns' codes make are listed from the rows as above (`rows_combos`), in the
  order of their first rows, and only the rows kept are built. `ADDCOLUMNS(SUMMARIZE(…), "x",
  [measure], …)` under a `TOPN` is read so too when each measure is one aggregation; a query
  variable that holds one of them is evaluated on first use, as one holding a
  `SUMMARIZECOLUMNS` was.
- **A `TOPN` whose first key is a grouping column** compares each value of that column once, however
  many groups have it (`first_by_code`), where it built and compared a value per group.
- **Tried and dropped.** Histograms of no more slots than rows: sums of doubles by 100,000 customers
  were 1.7 times faster, but a value could then differ in its last digit between two groupings of
  one visual, and `RANKX` gave some products another place (G493). Sums of doubles no longer depend on the
  way since (G772).

### The first rows of many groups (`preview_eval_leading.rs`, 2026-12-24, G686)

A table by columns of many values asks for its first 502 rows (`TOPN(502, SUMMARIZECOLUMNS(…), Customer[Name],
1, Product[Name], 1)`), and its grouping has a million. In the order of its own columns, the groups of the first
values of the first column come before all the others, whatever their values are. They are grouped alone:

- **When.** The groups there may be are estimated from the values of the columns, a small table's from the
  combinations it holds under its own filters (a month and its number make no more groups than the month, and ten
  members chosen no more than ten). With at least six rows of the facts for each, the one scan is most of the work
  and the grouping is made whole; 24 for measures that are not one aggregation. Where the rows can be read alone
  (below), it is made whole up to 1,048,576 groups only. Two count for each value of the column that has most, since
  they are put in order; and where few rows have a value, one for eight members of a dimension read to list its
  combinations of several columns. So is one over fewer than 131,072 rows, the combinations its dimensions have
  counted with them (524,288 where the rows cannot be read alone); from there to 524,288, one of no more groups than
  rows and no column of more than 16,384 values.
- **How many.** One grouped scan counts, for each value of the first column, the rows where a column the
  measures sum holds a value (every row for other aggregations): a measure blank in most rows has few groups among
  the first values. An exact sum's own scan tells it. The first values that have enough rows are put in order, not
  all of them.
- **In parts.** The rows of those values are grouped under one more filter. When they give too few groups, the next
  part is as large as the first one shows it has to be, and the last part is all that is left. A value that has very many
  rows by itself (a year) is cut by the next column of the order, the same way; how many groups it has says nothing of
  the next values (the blank of the facts without a member may be one group for a sixth of the rows). A part holds every
  value that ties with its last one, so no tie is cut.
- **The rows left are read alone** (`preview_eval_fewrows.rs`, 2026-12-25). When the measures read one table and the order
  has every column of the grouping, the rows of the values chosen are found by one scan once they are a quarter of the
  table or fewer, and each column is read there alone from then on: the cut by the next column, the groups, the
  aggregations. So are the rows that hold a value, when a quarter of them or fewer do. The members of a dimension
  without a fact are not listed, and the filters of a part are not looked for in every row again. What comes out is
  the list of the groups and the states of their aggregations, kept under the keys the evaluator looks them up by:
  the values are made by the same code as those of any grouping. Rows that tie by all the columns of the order are in
  the order of the whole grouping, which this list does not have: the part is then made the usual way.
  Every row has to have one member in each column: through a bridge between two tables it has several or none, a value
  with rows may have no group, and the parts are chosen by their rows as before.
- **When the next column does not cut.** Under 32,768 rows, or 262,144 where the next column has about a value for each,
  grouping them all costs less than putting its values in order twice. Nor does it when all the groups below the value
  are needed for the rows asked.
- **The first texts of many are tried.** Counting the rows of each of a million names takes a state for each. Where the
  column has 65,536 texts or more, the rows of twice as many of its first ones as groups are lacking are found
  at once; the others are counted only when these gave too few.
- **How large the next part is.** At the last column of the order a value is one group: as many values are taken as rows are
  lacking, whatever rows they have, one of very many rows apart. Before it, as many as the groups per value of the part
  before make likely.
- **Few groups on a plain table of states.** When the values chosen and the columns below them make 65,536 groups at most, and all
  the values of the columns fewer than the rows chosen, one scan under the filter makes them, without the list of rows.
- **What it covers.** Every direction; several columns; a grand total beside (`ROLLUPADDISSUBTOTAL` over all the
  columns, whose row is the grouping without columns); a `FILTER` on the values that compares them with
  numbers; a query variable that holds the grouping; measures made of aggregations by `+`, `-`, `*`, `/`, `DIVIDE` and
  `COALESCE`.
- **What it leaves to the whole grouping.** An order that starts with a value; `CALCULATE` in a measure (it may read
  other rows); a column that reaches the facts by several paths (many to many); a source read by statements; sums that could
  pass what Currency or a whole number holds, since the error of a group that is not read would not be told; an answer
  that has to say how many rows there are (`max_rows` under a memory cap, a page's visual).
- **Nothing is kept for it.** Each question scans the rows; what is kept between queries is what was.
- **A key's columns are followed, not mapped** (`preview_eval_codemap.rs`). The map from each key of the facts to a column of
  its dimension is made when a scan reads it whole; a few rows follow their own keys alone. Columns read through one
  key are combined for the keys the filters leave, not for all of them.
- **The first texts of many, without a key each** (2026-12-28, G992). Putting a text in order takes a key of all its letters. The last of the first texts met so far, by any thread, tells of most others that they come after it: by the weights of their characters where both are plain ASCII, else by what follows the start they share (long names that
  differ by their number), cut before a space or a digit (`collation::Bound`). Only the others have a key made.
- **The plan by blocks has the same rule** (2026-12-28, G992): who makes the groups of a part is a trait (`Maker`), and what it covers is more
  ([The first rows of many groups](batch-evaluation.md#the-first-rows-of-many-groups)).
- **Beside `preview_eval_topn_narrow.rs`** ([above](#first-rows-of-many-groups-preview_eval_topn_narrowrs-2026-12-24-g722)). One
  way does not do for both: this one needs values that a filter on a grouping column leaves as they are in the rows it
  keeps, and that one takes the others, `CALCULATE` above all, which it evaluates for the first groups under their own
  contexts.

Two changes serve other queries too. A grouped scan whose filters leave few rows numbers the combinations those rows
hold, where it had a group for every one its columns could make. The combinations a grouping's rows hold are put
in order by ranges, one for each thread. `TOPN` over a `FILTER` of a grouping reads the values from the grouped
scans, as it does without the condition.

### Ids far apart (`crates/scan/src/idtable.rs`, G652)

A value-encoded column's data ids are offsets from its smallest value: 20,000 order numbers 7,000 apart reach
140 million. The table giving each id its code had an entry for each number up to the largest (560 MB there), and
each grouped or filtered scan made another as long. Past 2^20 ids, 16 or more for each one held, an `IdTable` numbers
the ids held in ascending order (their places), and
every table has an entry for each place. Places ascend as the ids do, so segment and zone statistics skip the same
rows. A sum of the column itself still reads the ids as numbers. Nearer ids are looked up as before.

Nothing follows the range of the ids since G756:

- An id's place is found in a list of the ids held, cut by their highest bits into about as many buckets as there are
  ids (12 to 16 bytes an id with its code). It was a bit for each number of the range and a count for each word, 268 MB for
  numbers of nine digits.
- The first scan that groups or filters by such a column keeps the place of each row beside its id, bit-packed as the ids
  are (`Packed::number`): later scans unpack places, as those of a dictionary's column do. A column only added up
  never has them. Segments read on demand look each id up.
- A reader of a column collects the ids it meets in a hash table when the range passes 16 numbers a row
  (`crates/scan/src/idset.rs`), in place of a bit for each number and each thread.

### Lookups (`preview_eval_lookup.rs`, `Engine::codes_there`, G756)

- `LOOKUPVALUE` read its whole table at each call. From the second call on in a query, the rows of a search column
  are listed by value; a call reads those of its value, and with several search columns those of the one that has the
  fewest. Values are the same when `==` says so, or for a constant when the column stores them as one, by the keys
  both comparisons have. What those keys do not settle (a text looked for among numbers, NaN, numbers past 2^53)
  still reads the table.
- `TREATAS(VALUES(Target[Key]), Sales[Key])` looked each value up at every cell. The codes of one column are now
  matched with the other's once, as a relationship's are, and kept with those.
- Whole numbers and Currency amounts less than 2^32 apart are matched by an `IdTable`, not a hash of each.

### Looking for edges (`preview_eval_edges_tests.rs`)

The queries of `crates/engine/src/preview_eval_edges.txt` come in families: the first of each takes
a fast path, the others change one thing (one more column, a double, a condition on two columns, an
attribute of the same dimension). They run over a retail model unlike the bench's star (products
snowflaked over three tables, two facts, an inactive relationship, a column of each kind), made in
several shapes that change one thing of the data (sorted by date, blanks, missing keys, 41 years,
many products, few customers, decimals):

`BICRAFT_REAL_LIMITS=1 cargo test --release -p bicraft-engine edges_micro -- --ignored --nocapture`

(`BICRAFT_EDGES_DATA=calendar,doubles`, `BICRAFT_EDGES_ONLY=iter,cols`, `BICRAFT_EDGES_PATHS=1` for
the requests of each, `BICRAFT_MICRO_ROWS`.) It prints the time of each query beside the first of its
family and marks those past 3 times it. `BICRAFT_REAL_LIMITS`, read when the crate is compiled, makes
a micro-bench use the limits users get: the tests use smaller ones (`limit`, `preview.rs`), so that
small data reaches both sides of them, and a bench compiled without it measures those. In the gate,
the same queries are compared with the general evaluator on small data, and must read the facts a
few times whatever the cells (`no_edge_reads_the_facts_once_per_cell`), which no clock decides.

Measures: [benchmarks-log.md](../history/benchmarks-log.md#edges-of-the-fast-paths-2026-12-24).

## Lists of rows (`preview_eval_rowlist.rs`, 2026-12-25, G800, G801)

"The 100 largest orders", "every reading above 60 degrees": lists of the rows of a fact, written as
`TOPN(100, SELECTCOLUMNS(Sales, "order", Sales[Order], "amount", Sales[Amount]), [amount], DESC)` or
`FILTER(Sales, Sales[Status] = "late" && Sales[Amount] > 600)`. The evaluator made every row of the source, then
its columns, then kept a few. The store finds the few first.

- **`FILTER` over the rows of a table** is the filters `COUNTROWS(FILTER(…))` already read (`Engine::kept_context`): the
  rows are listed by one scan, in the order of the table, those equal to others kept. The same limits hold: a table with
  a blank row under `ALL`, or a condition no filter tells, goes the general way.
- **A list in the condition** (`Sales[Day] IN {DATE(2024, 5, 1), …}`) is a filter whatever its length and however its constants are
  written: what it reads is what its values and its left side read (`Engine::row_deps`).
- **Under filters, in one pass** (`Engine::first_kept`): each block is filtered, the places of the rows it keeps are compared with the last one
  wanted, and only those that pass are held. When all of them tie, the next key decides; with no key left, all stay.
- **`TOPN` and `TOPNSKIP`** over a table, `FILTER`, `CALCULATETABLE` or `ALL` of one, a variable that holds its rows, and
  `SELECTCOLUMNS` or `ADDCOLUMNS` of these. What is made is **a smaller table that holds every row the selection can
  keep**, in the order the whole one lists them; the selection then runs on it as before. So the order, the ties (all
  kept) and the blanks (first) are decided in one place, and a fast path that keeps a row too many is still right.
  - The order keys are columns of the table or `RELATED` ones; keys by the names `SELECTCOLUMNS` gives are followed to them.
  - Or expressions of the row alone, evaluated by blocks (`Program`) into the same places.
  - The columns are made for the rows kept only. An expression that fails on a row left out is still the list's error:
    columns, constants, sums and products of decimal and whole numbers never do; any other is evaluated for every row by
    blocks first, and the list goes the general way when one fails, or when it makes a text (which has the spelling
    of the first row that has it).
- **`SUMMARIZE` of columns** under a `TOPN`: the groups of the first rows, as many rows as it takes for the groups asked for.
  **A table visual** (`SUMMARIZECOLUMNS` of columns of one table, no value, ordered by one of many values) is the same, under
  filters of its own table alone, and unless two of the groups shown tie on every key: their order is then that of the
  whole grouping, which is made.
- **An iterator over named columns** (`SUMX(SELECTCOLUMNS(Sales, "a", Sales[Amount]), [a])`) and `COUNTROWS` of them read the
  table itself, the names replaced by what they stand for, for bodies that are numbers.
- **The first rows by a column.** Each value has a *place*, a number of 64 bits in the order of the values (the blank
  first; two values may share one, which only keeps a row more). A task of 65,536 rows compares places with the last one
  wanted so far, which the threads share; tasks whose zones hold nothing before it are not read.
  - A compressed column of numbers is read by its data ids: a scale of whole numbers rises with them, so they are the places; in
    a dictionary they say where the number is. A dictionary larger than the processor's cache, whose values several rows share, is read in its
    own order for its first values, then their rows are looked for.
  - A column of few values has its rows counted by value; those before the last value wanted are kept whole, and the
    rows of that one value are ordered by the next key.
  - Many texts: the first ones are looked for among the values, by their sort keys, then their rows.
  - Rows that all have the first place wanted (the blanks of a column of comments, of a measure seldom taken) are
    told apart by the next key alone, whatever the first one is. Rows blank on every key are ties, and all come.
- **A page deep in a list** (2026-12-26, G833, `preview_eval_rowpage.rs`): rows 5,000,001 to 5,000,100 are found by their rank, and neither
  ordered nor listed with those before them.
  - Written as `TOPN(100, TOPN(5000100, list, [a], DESC, [id], ASC), [a], ASC, [id], DESC)`, the outer keys being the first ones of the inner
    `TOPN` the other way round; as `TOPNSKIP(100, 5000000, list, …)`; or as `WINDOW(5000001, ABS, 5000100, ABS, list, ORDERBY(…))` without
    `PARTITIONBY` nor `MATCHBY`. The list is one of those above, in its place or held by variables, of the query (`DEFINE VAR`) or
    of its `EVALUATE`: a variable that holds a `TOPN`, a `SELECTCOLUMNS` or an `ADDCOLUMNS` there is evaluated on first use.
  - The places of some 32,000 rows taken all over the table give two places the page is between. One pass counts the rows before the first and lists those
    between the two; the count tells whether the page is there, and the bounds are drawn wider once when it is not. Many texts are compared with two
    texts in the same way, whose characters are weighed once (`Bound`, `crates/collation`), and those between the two a second time, so that few are ordered.
  - Of the rows at the first or the last place of the page, the next key keeps those wanted. Rows equal on every key all stay.
  - Since 2026-12-28 (G925): a loaded column whose numbers rise with their codes is read by its codes, compressed or not, and stretches of rows whose ids
    are all before the page or after it are passed over. The plan by blocks, which says how equal rows are ordered, is given those of the page alone and a few after.
  - What is made is a table of the page's rows and how many are before them (`Page`); the selection then runs on it as on the whole one, its
    count less by as many.
  - `WINDOW` puts blanks between the negative numbers and zero, and tells equal rows apart by a column of the list. It takes this way where the blanks
    are where `TOPN` has them (no blank, no negative number, texts, `FIRST` from the least on), and where a column of the list has a value of its own on
    each row; otherwise the whole list is made.
  - Not recognised, so the whole list is made: `PARTITIONBY`, `INDEX`, `EXCEPT` of two `TOPN`s, a filter on `ROWNUMBER` or `RANK`, a grouping
    (`SUMMARIZECOLUMNS` has ways of its own), a `VAR` inside a measure or under filters, an outer `TOPN` in another order.
- **`SELECTCOLUMNS` of columns** holds the codes of the rows (`Tuples`), not a row of values each: counting it, or reading one
  column, makes no row.
- **A range on a column of many values** (`FILTER(ALL(Scenes[North]), Scenes[North] >= 45.5 && …)`) compares the numbers where
  the dictionary stores them, a block at a time, with two bounds, and lists neither the values nor their codes. The
  codes it allows are tested as bits, eight times smaller than a table of booleans, up to eight million values.
  Two bounds of one column are joined into one filter before the scan makes its bits.
- **Whole numbers up to two billion apart** (sizes in bytes) keep their compressed ids. The least and the greatest of such a column, over every row, keep
  the place of each row's value from the first time on (`Packed::number`), as a grouping by it does.
- **Several filters** of a table of a million rows or more are read in the order of what each keeps of 1,024 rows taken all over the table, not of how many of its
  values it allows: "above 60 degrees" allows a quarter of the values and keeps no row to speak of.
- **One value or a few of a column of many** (2026-12-26, G833): `Sales[Order] = "SO-0042"`, a slicer on some identifiers. Up to sixteen codes
  allowed are looked for in the column's id table (by bisection where the codes rise with the ids), and no table as long as the column is made of the others (`few_ids`, `crates/scan`).
  A whole number in a column whose ids are a scale is told by the scale; other numbers are compared where the dictionary has them, and no list of allowed codes is made. Segments and zones that cannot
  hold their ids are not read; in the others up to four ids that are not neighbours are looked for in the packed words, one after the other.
  A text equal to a constant is looked up in the index of the values when another question made it; else, where only the case of ASCII letters counts, it is
  compared with the texts as long as it, where they are written out one after the other.
- **A piece of text** (`CONTAINSSTRING`) in a column whose texts are written out is looked for in 65,536 texts at once,
  one after the other in memory; which text an occurrence is in is asked only where there is one. Texts that are not all
  ASCII, and wildcards, are searched one by one.

Tests: `preview_eval_rowlist_tests.rs` draws lists, bounds and searches over random stars and compares them with the
evaluator without the storage engine, and with this path turned off.

## Columns made of an expression (`preview_eval_ofone.rs`, `preview_eval_made.rs`, `preview_eval_currentgroup.rs`, 2026-12-26, G848)

"By the first letters of the order number", "by the hour", "by the domain of the address": a column made in the query, then grouped, filtered or counted. The
evaluator made a row of values for each row of the source, evaluated the expression in each, hashed each answer, and made the rows again to sort them.

- **One answer for each different value.** An expression that reads one column, or two (of the table, a `RELATED` one, or a column of a table of the query) is computed once for each value the rows
  hold, by blocks on the worker pool (`OfOne`). A text is read where it is stored, and a piece of it is a piece of the stored one: no text is made but by `UPPER`, `LOWER`,
  `SUBSTITUTE`, `TRIM` and `&`, and the last one made is written in a buffer the thread keeps. Where each row has its own value, or the pairs of
  two columns may be more than a quarter of the rows, the same goes over the rows.
- **Only what is sure.** Functions of numbers and dates are the evaluator's own (`of_one`, `of_two`), a text is cut and searched as `TextOf` does. Whatever may not be the evaluator's answer
  (an error, a date joined to a text, a stored text compared as it is, a whole number past what a double holds) is no answer: the evaluator is asked for that value, on the first row
  that has it. When half of the first thousand are such, it is asked for all, as before.
- **The answers are numbered as a loaded column is** (`GrowingColumn`: texts stay in the buffers they were made in), then made canonical for the language of the model. The values are taken in the
  order the rows first have them, so that of two texts the store holds as one, the first row's is kept. Whole numbers under 65,536 (an hour, a length, a year and a month) are numbered through a
  table.
- **The table stays by column** (`Held::Made`, `Held::Numbers`, `Held::One` of `preview_eval_tuples.rs`): a code, a number or nothing a row, counted so against the query's memory. The columns `ADDCOLUMNS` gives the
  rows of a table of the model are held so too. Rows are still made for whatever reads them as rows.
- **What reads the codes**: `GROUPBY` (below), `DISTINCT` and `VALUES` of a table, `SUMMARIZE` by a column added, `FILTER` on one, and `TOPN`, which narrows the rows by each of its keys in turn before it makes any.
- **`GROUPBY`** numbers the combinations of the codes in the order of their first rows and adds up each iterator over `CURRENTGROUP()` for all the groups in one pass: `SUMX`, `AVERAGEX`,
  `COUNTX`, `COUNTAX`, `MINX` and `MAXX` of a column, a constant or any expression of the row, alone or inside another expression (`DIVIDE(SUMX(…), COUNTX(…))`). Up to 4,096 groups each thread adds its rows to
  sums of its own; past them each thread takes a range of the groups.
- **Conditions and iterators over the rows of a table** (`FILTER(Sales, LEFT(Sales[Order], 2) = "A1")`, `SUMX(Sales, IF(HOUR(Sales[At]) = 8, …))`) already evaluated such a part once for each value
  ([above](#row-expressions-by-blocks-preview_eval_blocksrs-2026-12-23-g234)): they use the same computation now, whatever the number of values.
- **Taken**: `LEFT`, `RIGHT`, `MID`, `LEN`, `UPPER`, `LOWER`, `TRIM`, `SUBSTITUTE` (every instance), `SEARCH`, `FIND`, `CONTAINSSTRING`, `CONTAINSSTRINGEXACT` (a constant looked for, of 64 characters at most), `&`, `CONCATENATE`,
  `VALUE`, `HOUR`, `MINUTE`, `SECOND`, `YEAR`, `MONTH`, `DAY`, `QUARTER`, `EDATE`, `EOMONTH`, `SQRT`, `EXP`, the logarithms, `POWER`, `TRUNC`, `ROUNDUP`, `ROUNDDOWN`, `QUOTIENT`, `CEILING`, `FLOOR`,
  `MROUND`, `ROUND`, `INT`, `ABS`, `SIGN`, `DIVIDE`, `WEEKDAY`, `WEEKNUM`, `FORMAT` by a constant, `+`, `-`, `*`, `/` of numbers, comparisons, `&&`, `||`, `NOT`, `ISBLANK`, `IF`, `SWITCH`, and `VAR`.
- **Row by row still**: `REPT`, `UNICHAR`, `UNICODE`, `DATE`, `TIME`, `MOD`, `REPLACE`, `IFERROR`, `SUBSTITUTE` of one instance, an expression of three columns, and a column held as values (a measure's result).
- **`TOPN` over such a table** (`first_held`) finds the last place wanted by the first key, keeps what comes before it, and orders what ties with it by the next key alone. A text is compared as it is with the last one
  kept where both are plain ASCII, and has a sort key only when that does not leave it out.
- **A calculated column of the model** of one or two columns is made the same way when a file is saved.

Tests: `preview_eval_made_tests.rs` draws such expressions over texts of several scripts, moments and numbers, in the ways above, and compares them with the evaluator without the storage engine, with the path turned
off, and on one thread.

## Writing large tables (2026-12-01)

A structural save (`table.import` into a PBIX) and a PBIX refresh used to load each table as one
`CellValue` per cell (24 bytes plus its text) and hand the whole table to the VertiPaq encoder.
They now keep each column as a
[`CodedColumn`](../../crates/vertipaq/src/coded.rs): its distinct values in first-occurrence order
(code 0 is blank) and a code per row, in as few bits as the codes need, built as the rows arrive
([`Codes`](../../crates/vertipaq/src/codes.rs): blocks of 16,384 rows, each packed over its smallest code, in one
buffer a column; 4 bytes a row before 2026-12-24). Values are told apart
exactly (reals by their bits, each kind apart), so a column reads back cell for cell.

- **Streaming.** A CSV file read by the fast path (`docs/formats/data-sources.md`, *Fast CSV
  loading*) is handed over one region (64 MiB) at a time (`bicraft_data::load_m_chunked`); each
  region's columns are typed, coded and appended, and the region's rows are dropped. Other
  sources (other M, DAX, workbooks) are evaluated whole, then coded.
- **Encoding from codes.** `encode_coded` assigns the data ids per distinct value (in
  first-occurrence order, the order a row-by-row pass gives) and maps the codes to them, so the
  output bytes are those of `encode_column` over the same rows. Text canonicalization and
  redaction map the distinct values only. A partition's segments are made from a range of codes and the ids the
  whole column was given (`encode_rows`), as soon as the column is encoded: its rows and the files of the whole
  column then go, and no partition builds the dictionary again (2026-12-24, G490).
- **Canonical text, once.** A text column mapped to the texts the model stores (its culture's
  comparison, and the trimming of imported text) keeps the mapping it was given
  (`CodedColumn::canonicalize`, a private field), so loading, the calculated columns and the
  encoder do not compare its texts again (G236). A value added to the column clears it, another
  culture or a trimming it did not have is not covered (`TextStorage::covers`), and nothing read
  from a file sets it. That a column's texts are all stored as they are is told from a hash of each
  one, made and sorted on several threads (`TextStorage::changed`, `all_apart`,
  `crates/vertipaq/src/system/collation.rs`): eight bytes at a time where only ASCII case counts, else over the
  bytes of its weights (`Collation::sort_bytes`), no key made. Where two hashes are equal, the repeated
  texts are looked for by shares of the hashes, their keys compared.
- **Texts where they were read** (2026-12-25, G806). A column of more than 16,384 texts most of which differ keeps them in the
  buffers its source gave ([`TextPool`](../../crates/vertipaq/src/textpool.rs)), not in a string each: the coded column,
  the evaluator (`Repr::Pooled`, `preview_store_values.rs`, from 262,144 texts on) and the encoder share them.
  `CodedColumn::value`, `distinct_len` and `pool` read them there; `distinct` writes them all out for a caller that
  wants cells, and adding a value to the column does too. Tags made while reading tell that they are apart in en-US;
  another culture's comparison still reads each text. The dictionary's pages are written 64 at a time,
  compared with the texts where they are (`texts_read_back`, `crates/pbix/src/structural.rs`), and the hierarchy is sorted
  with 16 bytes a text (`build_text_hierarchy`). Columns whose texts take more than the encoding room (512 MB) are encoded one after the
  other, the largest first. The files are the same to the byte.
- **Partitions joined** (2026-12-25, G821, [`JoinedColumn`](../../crates/vertipaq/src/joined.rs)). Each partition of a table is loaded by its own
  query, and their columns are put one after the other. Texts a partition left where they were read stay there when no two of the
  partitions' are the same but for their case, which the tags of the texts tell (`all_apart`): only the codes move. The parts wait until their
  texts are as many as those joined, so that the tags are read again a few times and not once for each of a hundred partitions. Where a text comes back in another
  partition, or a value is no text, the rows are looked up one by one as before. The column is the same, to the code.
- **Rows an import read** (2026-12-25, G806, `crates/engine/src/read_rows.rs`). `table.import {m}` reads every row to
  check and count them. The rows of a query over local files alone are kept, up to three quarters of the memory limit in all (they give way to what needs the room), and
  the first question about the table takes them, if its query, options and columns are the same and each file has
  the size and the time it had; a file modified less than two seconds before the import is read again. A save takes
  those of the tables it writes, on the same conditions, and does not read their files again (2026-12-26, G838), but for the large tables written after the
  largest one, whose rows would be held while it is; rows held
  give way to what needs the memory. A command that
  opens or refreshes lets go of them first. Not in server mode. They may take three quarters of the memory limit, or half of the
  machine's memory without one (4 GB where the system does not say it), since they become the table once it is asked about. A caller
  that wants fewer rows than there are leaves them where they are (both since 2026-12-25, G829).
- **The rows of a table never saved stay** (2026-12-25, G829) until its query, its columns or the model's language change:
  through `dax.clear_cache`, which only drops what was computed from them, and through edits of measures, relationships
  and the report. What is kept of a table goes by its name in lower case, which was looked for among the model's with the
  ASCII letters alone taken in both cases: the rows of `Écritures` were read again for each question.
- **Many numbers** (2026-12-26, G829 and G844, [`NumberPool`](../../crates/vertipaq/src/numpool.rs)). Past 65,536 distinct numbers of one kind,
  a loaded column holds them in eight bytes each, the lowest first as a `.dictionary` file has them, instead of a cell of 24. The rows that waited are
  numbered by all threads, and the new numbers are written and the codes packed by all of them too. The queries read them where they are, by code or by
  data id (`Pool::Numbers`, `crates/engine/src/preview_store_values.rs`), as does the encoder: the files are the same, to the byte.
- **The codes of a loaded column** (2026-12-26, G829 and G844). They are packed as they come (`Codes`, `crates/vertipaq/src/codes.rs`), in no word where they
  count up, and those of more than 1,048,576 rows are held in packed segments as a stored column's are (`Codes::packed_of`,
  `crates/engine/src/preview_store.rs`). Up to there the evaluator holds four bytes for each row, and those of 65,536 values or more, numbered together, are kept so
  from the start.
- **Columns of many values** (2026-12-26, G838). A column of numbers is written without a cell for each of its values:
  the ids of a value-encoded one are in the order of the values already, those of a dictionary are sorted by a word made of each value
  (`number_members`, `build_ordered_hierarchy`), and what the files decode to is compared a part at a time (`numbers_read_back`). The bins
  of a `.hidx` are shared out between the threads, each going through all the ids. Texts held as cells, over 4,096 of them, are
  copied into a `TextPool` first and take its way. The segments' ids are packed by a loop made for each width (`bitpack.rs`), and
  one look at every 32nd row tells that a segment has no run of 64. The rows of a relationship's keys are found by a table when
  they are whole numbers close together, by a hash when not (`Rows`, `relationship.rs`; by sorting both sides before 2026-12-28).
  The partitions of a table are encoded side by side. The files are the same to the byte.
- **Read back from storage.** A refresh that only recomputes a table's calculated columns reads its data
  columns back by distinct value (`DataModelEditor::column_rows`), makes their texts canonical once, as those
  of a load, and gives the evaluator the same coded columns: none is expanded to a value per row
  (since 2026-12-23, G236).
- **Tables never saved.** A visual or a check reads such a table chunk by chunk into coded columns
  (`load_rows`, `crates/engine/src/preview_store.rs`), and a check of one column (the "one" side of a
  relationship, a date table's key) keeps that column alone (`Ctx::checked`, `preview.rs`): every row is
  still read, so a value that does not load is the same error. Rows an earlier session kept
  ("Tables kept between sessions") are taken instead, and one column read alone is not kept for the next.
- **The "one" side of a relationship** is checked on the column's distinct values: without a blank
  and with as many values as rows, they are the rows. Rows are read only to name the one at fault.
  Of a table just imported, the column comes from the rows the import read, which stay for the first question, and
  its codes tell the first blank or repeated row when its values are known to be as many keys, as numbers of one kind are and
  texts apart in the model's language: whatever the number of rows, where past 5,000,000 nothing was checked (2026-12-25, G829).
- **Memory.** Reserved against the memory limit: the stored part and its backup, the coded columns' heap (codes,
  distinct values, their text) as they load, then the encoded columns and the new backup
  ([beyond-ram.md](beyond-ram.md#lot-5-a-guaranteed-ceiling), `write_memory.rs`). The values are freed once
  encoded, and the new backup is written over the stored one when nearly all of it stays in place
  (`bicraft_abf::Backup::over`). Measured in `docs/history/benchmarks-log.md` (*Tables over 16.7 M rows*, *Large files on
  a small machine*).
- **One table at a time (2026-12-24, G438).** Each table is encoded once its rows are there
  (`DataModelEditor::encode_table`, `crates/pbix/src/structural/early.rs`) and lets go of them while the others
  still load. The write takes the encoded columns as they are (`with_encoded`): the files are, byte for byte, those of
  values handed over together. The values that stay are those the write asks for again: the unique end of a
  relationship, the levels of a user hierarchy, a column another not encoded yet is sorted by. A calculated column or
  table that reads a table already encoded reads its columns decoded from their files, each when it is first read
  (`LateColumn`, `preview_store.rs`). A column that cannot be encoded yet (sorted by a calculated column), and a table
  under 4,096 rows, wait for the write.
- **No two forms of a column (2026-12-28, G438).** The files of a column, its dictionary and its hash index as they are made, go to a
  temporary file past the first 128 MiB of a write (`SetAside`, `crates/env/src/aside.rs`), and so does the new part. The dictionary set aside is read back a page at a
  time (`dictionary_holds`, `crates/vertipaq/src/stored.rs`); the bins of a `.hidx` that does not stay in memory are filled in four rounds; the
  values of a value-encoded column are read where they are, not listed; the keys of numbers are sorted once their values read back are gone; an
  attribute hierarchy holds its members once. Encoding a column of 30 M different values takes 19 bytes a value beside its rows for texts (32 before), 21 for
  identifiers that count up (35), 26 for scattered numbers (43), measured. The rows an import kept, or that waited while a table loaded, are numbered one large column after
  the other (`turns`, `pbix_struct.rs`). `Session::set_writing` tells which table is loaded or written.
- **The keys of a relationship** (2026-12-28, G974). They are listed nowhere. Those of the from column are read a part at a time where they are (`Keys`,
  `crates/pbix/src/structural/keys.rs`): in the `.dictionary` just written, set aside or not; from their data ids alone, a bit each, when the column has no dictionary; in the pool of its
  texts. Those of the unique end are its rows, held in eight bytes a number or in their pool. Beside them a row takes ten bytes while its key is looked for (a hash, and a place in a table half as
  large again as the rows), or eight when the keys are whole numbers close together. The hash is another at each run, so that no file can be made to slow it down. The files are the same to the byte.
- **A project's refresh** (2026-12-28, G438) loads its tables as a `.pbix`'s does (`refresh_rows.rs`), each coded as it is read. Once those loaded take 128 MiB, their columns go to a temporary file as the bytes
  the project's data file has, but for those of less than a byte a row, and the file is compressed from there, a piece at a time. The rows of the last refresh stay in its file until some are needed: those of
  the tables not refreshed, or whose query and sources are the same. An expression reads back the columns it names. The evaluator takes each column of that file once, and what the file gave goes then
  (`OwnRows`, `preview_own_rows.rs`, G916).
- **Tables read at once.** Under a memory limit another table starts to load only while half of the limit is free, and
  one refused beside others loads again by itself once they are done, the tables left then loading one at a time
  (`run_within`, `refresh_parallel.rs`): a table is refused only when it does not fit alone.
- **Rows.** At most 1,999,999,997 rows a table (`bicraft_vertipaq::MAX_TABLE_ROWS`: a column holds
  at most that many distinct values, and the row-number column has one per row); the system
  tables and the row-number column follow. The M step budget of these loads scales with that
  cap; memory is bounded by the memory limit and the loader's budget.

## Query detail

`dax.evaluate {detail: true}` and the Performance analyzer's events list the requests the
evaluator makes to the column store (`preview_eval_trace.rs`, [mcp.md](mcp.md#query-detail)):
the grouped scans of `entry` (with their cache: kept, folded from a finer scan, or a
report-derived aggregation), `prefetch_sums`, the groupings, distinct values, visible rows and
`ALL` tables, and the `SUMMARIZECOLUMNS` tables kept whole. Each hook is a wrapper around the
function it times; the trace lives on the preview state only while a caller asks for it, so with
the detail off a hook is one test of an empty option and nothing is allocated. Times come from
the evaluator's own monotonic clock; nested requests count once, in their parent.

Cost, measured on 2026-12-03 (BIcraft's own numbers, release build, the 1,000,000-row star of
`storage_micro`, 20 scan threads, one machine): with the detail off, Q01–Q22 cold took 51.0,
60.2 and 52.9 ms on the commit before and 50.4, 58.7 and 53.1 ms with the hooks, runs
alternated: no difference above the run-to-run noise. With the detail on
(`trace_overhead`, ignored, cold medians off then on): most queries within a few percent; a query
that makes many requests pays for each one listed, Q13 (about 1,000 requests, one per cell of a
grouping) 5.3 ms off and 12.6 ms on, measured. Warm totals 7.4 ms off and 7.8 ms on.

## Tests

- `storage_engine_matches_*`: the 22 bench queries and the edge cases (E01–E14) against the
  reference evaluator, on clean and dirty data (unknown keys, blanks), compressed and in memory,
  and on sales sorted as VertiPaq sorts a segment (long runs, RLE).
- `storage_fuzz_matches_the_reference_evaluator`: random queries (shapes of the bench, filters,
  `CALCULATE` modifiers, `USERELATIONSHIP`, a bidirectional relationship, orphan keys, negative
  and blank values, rollups, counted groupings), each run cold and warm against the reference;
  deterministic by seed (`BICRAFT_FUZZ_SEED`, `BICRAFT_FUZZ_CASES` for more cases; a failure
  prints the seed and the query shrunk to its smallest failing form).
- `storage_results_are_the_same_bits_on_any_number_of_threads`: 1, 2, 8 and 20 threads, double
  sums included (fixed reduction order).
- `pool_*` (scan crate): results in task order, a panicking task reported as a failure while the
  pool keeps working, nested loops, and the background job's loops kept off the foreground
  workers (checked by worker thread name).
- `storage_caches_follow_the_model_and_the_data`, `storage_caches_follow_the_clock_and_allselected`,
  `storage_engine_keeps_no_result_across_redefined_measures`: a model edit, new data,
  `dax.clear_cache`, another session, a redefined measure, a moved clock and another outer
  selection under `ALLSELECTED` all give fresh results.
- `storage_currency_sums_are_exact_and_overflows_fail_as_the_reference`, and the scan crate's
  encoding edges (blocks and segments boundaries, runs across blocks, mixed encodings, negative
  bases, blanks, empty segments).

What they found: text-keyed caches that ignored a redefined measure; an expression cloned for
analysis whose columns resolved by a reused address (the wrong column); iterator results kept
across a change of the clock.

### The cuts drawn at random (2026-12-28, G919)

The engine cuts its loops into tasks, blocks, segments and groups, and takes one way or another by size. A fault at such a seam gives a wrong figure on large data alone, where nobody compares it with anything. So each of these sizes is a `Seam`
(`crates/env/src/seams.rs`): a constant in every program, and in the tests alone a number that may be drawn from a seed, the same for all the threads of a question. [seams.md](seams.md) lists them all.

- **A constant in a program**: the feature `drawn-seams` is asked for by `[dev-dependencies]` only. The release build of `bicraft-vertipaq` has the same instructions with and without the change in all its 1,356 functions, that of `bicraft-scan` in 1,823 of 1,827; the four others are
  the start of a parallel loop, two instructions longer.
- **`batch::seams_tests`** asks the random questions of the other comparisons twice: the plainest way (one thread, the narrowest vectors, the program's own sizes, which so few rows never reach), then with every cut drawn, on 1, 2, 3 or 7 threads, over columns made ready or as an import leaves them. The answers
  are the same to the bit, errors and blanks among them. The rows are 0, 1, one below, at and one above the cuts, or 2,047 to 7,050. The plain answer is itself held to the general evaluator by the other comparisons.
- **A cut is told by its name, its sizes and its step.** Kept by the name alone, three cuts of one name and two sizes were mixed until 2026-12-31, and the tests saw wrong sums that no program gives ([G1363](gaps-done.md#g1363-three-cuts-of-one-name-made-the-tests-of-large-tables-see-wrong-figures-2026-12-31-closed-2027-01-01)).
- **A failure names its cuts**: every other one is given its own size again as long as the answers still differ, so that one to three are left. `asked_under_cuts` asks one question under cuts given by name.
- **`seams_tests` of `crates/scan`** runs the kernels' comparisons with plain loops under drawn cuts; **`widths_tests`** has each loop compiled for wider vectors at 128, 256 and 512 bits, at every length from 0 to 131, with the extremes, blanks, NaN and infinities at any place.
- **Stops** (`a_question_stopped_anywhere_says_so_and_leaves_nothing_behind`): a question is stopped at any of the moments it looks at the clock, by its time or by its caller, at any look inside a loop, or held to a cap of memory of 64 bytes to 128 KB. It says so in the words of that stop, no byte stays reserved, and the same session then answers it
  as if it had never been stopped.
- `BICRAFT_FUZZ_CUTS=2` has every comparison of the plan ask its own questions over its own models so; `BICRAFT_DRAWN_SEAMS=seed` runs any test of the three crates under one draw. `BICRAFT_FUZZ_ROWS=140000` asks the same questions of tables that cross the program's own sizes, on one thread and on several. All of them, and more questions, run at night ([ci.md](ci.md)).

**Faults put on purpose**, one at a time, in a build that was thrown away: the first row of each morsel, the first bit of each part of the bitmaps of a distinct count, the first row of each range of groups, the last lane of a vector of 512 bits, the first row of each task of an expression, the first text of each step of a pool of texts.
The comparison under drawn cuts finds all six and names the cut of each. The 67 random comparisons there were before, run whole on the same builds, find the first, the fourth (on a processor with such vectors) and the fifth, and miss the three others.

**Faults it found** in the plan by blocks, off by default: a wrong number for an error over 4,096 rows, and a refusal over 2^24 pairs. Both are corrected ([G919](gaps-done.md#g919-bounds-of-the-parallel-loops-and-of-the-scans-that-no-random-comparison-of-the-engine-crosses-2026-12-27-closed-2027-01-01)).

### The sizes that ship (2026-12-29, G1060)

The tests of the engine lower most of its sizes, so that a few rows reach each way. What large data alone does, or what a lowered size spares, is asked by other runs:

- **`BICRAFT_REAL_LIMITS=1`**, read when the tests are built, gives them the sizes of the program. The comparisons then ask what is answered, not which way.
- **`BICRAFT_FUZZ_ROWS=140000`** gives every model of every comparison of the plan by blocks so many sales, and **`BICRAFT_FUZZ_MEMBERS=20000`** up to so many products, and one time of two as many tags. A question left unanswered after 20 seconds is counted and passed over; where the general evaluator
  gives up, the engine that leaves is compared, and what differs is printed. Both runs are at night ([ci.md](ci.md)).
- **`limits_tests::at_full_size`**, a tool, asks 22 questions of 10 million rows, stops each at several moments of its time, and prints how late it ended and what the process took beside what the question says it held:
  `BICRAFT_REAL_LIMITS=1 cargo test --release -p bicraft-engine at_full_size -- --ignored --nocapture`.
- **`limits_tests::by_members`**, a tool, asks what each member asks of the others (ranks, stretches, joins) of models of 1,000 to 1,000,000 members, on 1 and all threads, and prints how the time grows and why rows were asked one by one
  ([G1094](gaps-done.md#g1094-what-each-of-a-million-members-asks-of-the-others-2026-12-29-closed-2027-01-01)): the same command with `by_members`; `BICRAFT_LARGE_MEMBERS`, `BICRAFT_LARGE_ROWS`, `BICRAFT_LARGE_SECONDS` and `BICRAFT_LARGE_ONLY` choose what is asked.

## Micro-bench

The development loop runs in seconds on synthetic data built in memory, without Desktop, CSV
or files:

- kernels alone, rows per second and thread scaling:
  `cargo test --release -p bicraft-scan micro -- --ignored --nocapture` (`BICRAFT_MICRO_ROWS`,
  default 1 M; `BICRAFT_SCAN_THREADS`, `BICRAFT_MICRO_THREADS`, and the threshold overrides
  `BICRAFT_SCAN_ROWS_PER_THREAD` / `BICRAFT_SCAN_PARALLEL_MIN_ROWS` / `BICRAFT_SCAN_EVERY_GROUP_BYTES`);
- the grouped sums on the bench's shapes (Q03, Q04, Q05, filtered, a value table, one group per
  customer), 1 and all threads: `cargo test --release -p bicraft-scan kernel_micro -- --ignored --nocapture`
  (`BICRAFT_MICRO_ROWS`, default 10 M; warm-up and at least 0.3 s per case, or the first cases
  are timed on parked cores);
- the worker pool: wake cost against scoped threads, and a foreground scan's latency under a
  background loop: `cargo test --release -p bicraft-scan pool_ -- --ignored --nocapture`;
- the engine bench's star schema (same generator as `xtask/src/engine_bench.rs`), columns put
  straight into the preview cache, the sales columns kept compressed as VertiPaq segments of
  65,536 rows (alternately bit-packed and hybrid RLE; `BICRAFT_MICRO_PLAIN=1`: in memory):
  exactness of the storage engine against the reference evaluator on the 22 bench queries plus
  edge cases, clean and dirty data (unknown keys, blanks), compressed and in memory:
  `cargo test -p bicraft-engine storage_engine`; time per query, first run, *cold* (caches
  emptied by `dax.clear_cache` before each of 3 runs, median) and *warm* (median of 3), with the
  rows of compressed columns an evaluator path had to unpack:
  `cargo test --release -p bicraft-engine storage_micro -- --ignored --nocapture`
  (`BICRAFT_MICRO_ROWS`, `BICRAFT_MICRO_REF_ROWS` for the reference's timings,
  `BICRAFT_MICRO_ONLY=Q05,Q13`, `BICRAFT_MICRO_QUERY` for other queries, `;;` between them;
  `BICRAFT_MICRO_SORT=1` sorts the sales of each million rows by quantity then store, as
  VertiPaq orders a segment, which gives the long runs and RLE segments of a real file).
- the bench variants (a big customer dimension, skewed keys), every column compressed, with the
  reference's answer compared on small data:
  `cargo test --release -p bicraft-engine variant_micro -- --ignored --nocapture`
  (`BICRAFT_MICRO_VARIANT=bigdim|skew`, `BICRAFT_MICRO_ROWS`, `BICRAFT_MICRO_DIM_ROWS`,
  `BICRAFT_MICRO_PRODUCTS`, `BICRAFT_MICRO_REF_ROWS`, `BICRAFT_MICRO_ONLY`, `BICRAFT_MICRO_QUERY`);
- what a query costs before it reads data on a large model (validation, evaluator setup):
  `cargo test --release -p bicraft-engine query_overhead_micro -- --ignored --nocapture`
  (`BICRAFT_MICRO_TABLES`, `BICRAFT_MICRO_MEASURES`).

The full engine bench on real files (`docs/history/benchmarks-log.md`) runs only at milestones.

## Beyond memory

Designed and staged in [`docs/dev/beyond-ram.md`](beyond-ram.md). Lot 1 is a **memory budget**
(`BICRAFT_MEMORY_BUDGET`, or `dax.memory {budget}` per session; default unlimited, nothing
changes): under it the decompressed backup moves to a temporary file read by positional reads,
decoded columns are kept within the budget (their values and unpacked codes first, then whole columns,
never one a query is using), the storage engine's caches are capped at a quarter of it, their largest results
dropped first, and a column that cannot fit is refused with a clear error. Lot 2: under a budget the `DataModel` part stays in
the package file and is decompressed as a stream (read-ahead, workers across pieces, parallel
positional writes) straight to the temporary file, from which the model and the column index are
read; nothing whole is held at open. Lot 3: a column over half the budget (or over the budget once
decoded) is read segment by segment: `Packed` reads a segment through one accessor, from the column
or from a `bicraft_scan::lazy::Lazy` that reads it from the backup through the session's bounded
segment cache, so every kernel works unchanged and the codes are those of the column read whole.

Lot 4 bounds **one query's memory by bytes** (`dax.memory {query_budget}`, `BICRAFT_QUERY_BUDGET`,
by default the memory budget): a meter per evaluation (`preview_eval_mem.rs`) reserves the big
allocations before they are made (groupings, value vectors, scan states, masks, materialized
tables, sort keys, answer rows) and counts every large table an expression returns while it lives;
over the cap the query is refused with an error naming the part. Exact strategies keep answers
within it: groupings are flat (4 bytes per code); `TOPN` over a large grouping (and an `ORDER BY`
cut by `max_rows`) goes block by block through a bounded heap of the best keys; radix-partitioned
scans route their rows by windows (`scan_groups_within`); scans use fewer threads when their
states would not fit. Lot 5 is a **process-wide limit** (`BICRAFT_MEMORY_LIMIT`, crate
`bicraft-mem`): kept columns and caches, query memory, background builds and decompression
buffers, saves and refreshes all reserve against one pool before allocating; a reservation that does not fit evicts
first (the session's own caches and columns, then other sessions'), then is refused cleanly;
running queries share the limit fairly; aggregation builds yield. Default: no budget, no limit,
nothing counted.

## BIcraft's own data snapshot

`model.refresh` (Databricks and other sources BIcraft refreshes itself, `crates/engine/src/refresh.rs`)
writes `.pbi/bicraft-data.bin`: rows as values (`bicraft_data::store`), read back into columns
of one code per row. To run the same engine on it, the snapshot should store each column as
BIcraft's VertiPaq encoder writes it (`crates/vertipaq/src/encode`, already used to write PBIX
data): dictionary or value encoding, bit-packed and RLE segments with their statistics, then
read it into `Packed` columns exactly as a backup is. Not implemented yet: the snapshot keeps its
row format, and its columns use the in-memory path.

## Results

On the engine bench (`docs/history/benchmarks-log.md`, "Scaling from 10 k to 100 M rows"), 2026-10-24 evening (commits up to `7912181` for 50 M and 100 M, `23952fd` for the other sizes):
22/22 queries return Desktop's results at every size from 10 k to 100 M rows, and none is
refused (before the storage engine: up to 8 refused at 50 M, all 22 at 100 M). The cold gains of
Q01 and Q02 come from the segments' statistics (a precomputation read with the column, see
"Data"), not from scanning faster. Peak memory at 100 M is 6.6 GB, most of it the formula
engine's one row per customer (Q17, Q18). Later measurements, with absolute times per tier, are
in `docs/history/benchmarks-log.md`.

## Limits

| Limit | Value |
|---|---|
| Grouping combinations of one `SUMMARIZECOLUMNS` (`dax.evaluate`) | 50 M, those the rows hold when every value needs a row |
| Grouping combinations of a visual | 20,000; 5 M when all its values are computed over its cells at once |
| Row visits of one query (`dax.evaluate`) | 2 × 10^11 |
| Row visits of a visual, within 5 s | 4 × 10^8 |
| A row visit | an expression evaluated in a row; 8 rows of a pass over the codes of a column or over a mask, which cost about as much (`SCANNED_PER_VISIT`, 2026-12-24, G643; one each before, so that a page refused what a query answers in half a second) |
| Groups of one grouped scan | 2^26, and 512 MiB of state; past them those the rows hold |
| Histogram slots | 4 Mi |
| Distinct counts of one grouped scan kept as bitmaps (beyond: sorted lists of the codes met) | 64 MiB |
| Code sets folded as grouping filters | 8,192 codes per column, 16,384 groups per request, or one per 8 rows of the table |
| Cached aggregations (kept between queries) | 2 GiB (the largest dropped beyond) |
| Segment skipping | any id range; zones of 64 Ki rows (zone maps), not for segments read on demand |
| Decompressed backup in memory | 8 GiB |
| Table rows | 2 × 10^9 (32-bit codes and row numbers) |
| One query's formula-engine memory | `query_budget` (default: the memory budget; none without one) |
| Process memory (reserved allocations) | `BICRAFT_MEMORY_LIMIT` (default: three quarters of the memory that the machine or its container has for the process now on Linux, none elsewhere) |
