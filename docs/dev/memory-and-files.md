# Memory and files

What a session holds in memory, how much it may hold, how a file is opened and written, and what stays on the computer between two sessions. How a question is answered from these
columns is in [engine.md](engine.md); what an edit leaves for a crash is in [recovery.md](recovery.md); the layout of the files is in the format notes ([abf](../formats/abf.md),
[vertipaq](../formats/vertipaq.md), [xpress9](../formats/xpress9.md), [pbix-package](../formats/pbix-package.md)).

Three rules hold everywhere:
- **Memory is never traded for a wrong answer.** A question gets the same answer under every limit, or a clear error.
- **Sizes that come from a file are hostile.** They are checked before anything is allocated.
- **What can be made again can be dropped.** Only the data itself and unsaved edits cannot.

## What a session holds

| What | In which form | Until |
|---|---|---|
| The package | its parts; a stored `DataModel` of 2 MiB or more (`RANGED_FROM`) stays in the file | the file is closed |
| The stored data | one of three backings, below | the data change |
| Decoded columns | compressed, as the file has them | dropped under a budget, or the data change |
| Tables made from a query or an import | coded columns, or rows not coded yet | their query, columns or the model's language change |
| Tables of a column (order, index, counts) | beside the column (`Derived`) | with the column |
| Rows read from a database, not saved yet | coded columns (`fetched.rs`) | a save, or another query |
| Relationship maps | a row or a code for each key | the data or the model change; they outlive their columns |
| Results of scans, kept tables | the storage engine's cache (`Store`) | `dax.clear_cache`, a change, or room is needed |
| Aggregations made for the report | small tables | the data or the model change |
| Answers of the visuals | JSON, shared by all callers of the session (`preview_answers.rs`) | the least recently used go first |

`VertipaqStore` (`crates/engine/src/preview_store.rs`) is the stored data. Its `Backing` is one of:
- `Memory`: the backup decompressed whole. Small parts and a project's `cache.abf`.
- `Compressed`: the `DataModel` as it is, in the package file or in memory; blocks are decompressed when a column needs them.
- `File`: the backup decompressed in a temporary file ([The backup under a limit](#the-backup-under-a-limit)).

A change must respect: a column is read again from the same backup with the **same codes**, whichever backing or way of reading gave it. Every cache keyed by column and code relies on
it.

### Columns kept compressed

`ColData` (`preview_store.rs`) maps each row to a code into the column's distinct values. Code 0 is blank. The other codes are numbered in the order the rows first meet the values.

- A stored column keeps its segments as they are in the file (`Packed`, `crates/scan/src/packed.rs`): packed ids, runs, or ids that follow one another. A table gives the code of each
  id. The scans unpack a small block of rows at a time.
- Each segment has its range of ids, its sum and its blanks. They belong to the column: `dax.clear_cache` keeps them.
- Codes are numbered on every thread (`first_met`, `crates/scan/src/firstmet.rs`), and give what one pass in order gives.
- `Codes::plain` unpacks one code for each row, for the few paths that need it. Avoid it: it is large.
- A loaded table of more than 1,048,576 rows (`KEPT_ROWS`) has packed segments too. `ColData::into_loaded` ends every way into the store, so a table is held alike whether it was
  loaded, calculated, refreshed or read from a kept file.
- A column whose values lie on a line over their ids is summed from the ids. Its values are numbered only when a question groups or filters by them (`Values::later`).

What is computed from a column stays with it. `dax.clear_cache` drops what came from the rows (rows by code, first rows) and keeps what came from the dictionary (order, index,
numbers).

Tests: `preview_held_tests.rs` compares every way into the store; the tests of `firstmet.rs` compare the codes.

### Values read when a query needs them

A stored column of 262,144 values or more (`STORED_FROM`, `crates/engine/src/preview_store_values.rs`) does not write its values out. It keeps the id of each code and, once a question
needs a value, the `.dictionary` file as it is stored (`StoredDictionary` and `IdDecoder`, `crates/vertipaq/src/stored.rs`).

- **Counting, grouping and joining read no value.** Keep it so: do not ask for a value to compare codes or tell blanks.
- The dictionary's bytes are reserved before it is read. A refusal or a read error voids the whole evaluation: what it made is dropped, and the next question reads the column again. A
  blank must never stand for a value not read.
- Texts decoded again and again are written out, one after the other, in place of the dictionary (`Values::keep_read_again`), where they take a quarter of the question's budget at most.
- Up to 1,024 texts of a large dictionary are read from their own pages (`crates/vertipaq/src/some.rs`).
- A dictionary whose texts are not in the order of their handles is decoded whole.
- A loaded column of many texts keeps them in the buffers of its source (`TextPool`); one of many numbers keeps eight bytes for each (`NumberPool`). Loops over many texts write over
  the last one instead of allocating (`Values::with`, and `Spare` in `preview_sort.rs`): with some allocators, threads that allocate a text for each row wait for one another.

Tests: `memory_values_tests.rs`, `preview_sort_tests.rs`, the tests of `stored.rs`.

### Columns of an import made ready when they are read

`table.import` reads, checks and converts every row, and keeps each column in few bytes without coding it (`crates/vertipaq/src/later.rs`, `GrowingColumn::append_later`, `KeptRows`):
whole numbers, days and amounts as their distance to the least of their chunk, the codes a Parquet file already had, long texts in the pages they came in.

- `WaitingColumn` (`crates/engine/src/preview_store_waiting.rs`) codes a column when a question groups, joins or filters by it. Everybody else who wants it waits for that one making.
- Sums, counts and ranges read the rows as they were kept (`crates/vertipaq/src/asread.rs`), for the first questions only: past `MOST_SERVED` or `MOST_SERVED_APART` of them the codes
  are worth making. A column with nearly one value for each row is always read as kept.
- The columns a question names are made ready together (`preview_eval_readied.rs`). Under a limit, only as many as fit.
- The others are coded in the background (`make_ready`) once the answer was sent and the session has been idle for a moment.
- Such rows are given to the first question or the next save only if each file still has the size and the time it had (`crates/engine/src/read_rows.rs`). They take three quarters of
  the memory limit at most and give way to what needs room. A server keeps none.

A change must respect: a column made ready is, to the code, the one that appending each chunk makes. The numbers come back to the bit. `growing_tests.rs` and `read_rows_tests.rs` check
it.

### Kept from one click, edit or save to the next

- **A slicer clicked again** (`Engine::by_choices`, `preview_eval_refold.rs`). When a question filters a column otherwise than the one before (`Choices`), the scan is made once by the columns of
  the slicers that were clicked beside those asked for, and kept; this choice and the next ones are cut from it by a fold. Not taken: more than a group for 16 rows, less memory to spare
  than twice the groups take, first and last values not in order yet, distinct values of more than 8 bytes a row or 64 MB (`BYTES_A_ROW`, `dense_distinct_limit`). Several sums read in one scan
  (`prefetch_sums_scan`) go by the same columns (`choices_of`). Tests: `a_slicers_next_choices_read_no_row`, `every_kind_of_value_follows_a_slicer_without_the_rows`.
- **Rows looked for among those known** (`PredSet::among_known`): where some filters keep one row in 32 or fewer, a measure's own condition is looked for among these. Test:
  `a_condition_beside_slicers_reads_the_rows_they_keep`.
- **A save that changes no figure** keeps the visuals' answers: `before_save` notes their version, `after_save` says the file just written is the same (`Answers::version_of`). Not for a
  project, nor where a table or a calculated column is computed in the session. Test: `a_save_keeps_the_answers_of_the_visuals`.
- **An edit** computes again only the calculated columns and tables that read what it changes: each has a print of what it reads (`crate::recalc::prints`). Past 256 of them, all are computed
  again. Test: `an_edit_computes_again_what_reads_it_alone`.
- **`dax.clear_cache` runs beside the questions being answered**: it counts one more emptying (`Answers::emptied`), and each state empties its own caches when it meets a count it has not
  followed, before it answers. What a question begun before gives back is dropped, but for decoded columns and the codes of relationships.

## Memory limits

### The settings

| Setting | Bounds | When it says nothing |
|---|---|---|
| `BICRAFT_MEMORY_LIMIT` | what the whole process reserves | the programs follow the machine; a library has no limit |
| `BICRAFT_MEMORY_BUDGET`, or `dax.memory {budget}` | what a session keeps between questions | half of the limit; none without a limit |
| `BICRAFT_QUERY_BUDGET`, or `dax.memory {query_budget}` | the working memory of one question | the memory budget |
| `BICRAFT_SPILL_DIR` | the folder of large temporary files | the system's temporary folder |

- Sizes are bytes, or a number with `K`, `M`, `G` or `T` (`300M` is 300 MiB). `0` or `unlimited` means none.
- An unreadable variable counts as not set. A bad parameter of the command is an error.
- The budget is never above the limit. Each variable is read once per process.
- `bicraft-cli serve` always has a limit: `--memory-limit`, else the variable, else two thirds of what the machine or its container has but for 256 MiB, else 4 GiB (`memory_limit`,
  `apps/bicraft-cli/src/serve_cmd.rs`). It refuses `unlimited`.
- On Linux `/tmp` may be in memory. Point `BICRAFT_SPILL_DIR` at a disk.

`dax.memory` without parameters reports all of it: what is kept, evicted, reserved and refused, the backing of the stored data, and the highest points. The same numbers reach
`/metrics` on a server ([its series](../server/monitoring.md#every-series)).

### The limit that follows the machine

`bicraft_mem::follow_system` gives the command line and the app three quarters of what the process may hold **now**: what it holds, and what the machine and the containers above it
have left. It is looked at again ten times a second at most, as questions start and memory is reserved. When other programs take memory, BIcraft refuses more or keeps less instead of
being ended by the system.

- The numbers of each system are in `crates/mem/src/machine.rs` (Windows, macOS) and `memory_seen` in `crates/mem/src/lib.rs` (Linux: `/proc`, control groups, `ulimit -v`).
  `cargo run -p bicraft-mem --example memory_seen` prints them.
- `Pool::chosen` tells a limit somebody set from this one. Only a chosen limit or budget sends the backup to a temporary file.
- Under this limit a small model is not counted at all: one whose backup is a sixty-fourth of the limit or less (`Memory::weigh`, `LIGHT_SHARE`). Counting would only cost time.
- A limit somebody set does not move, nor does a server's.

### What the limit counts

`crates/mem` is a foundation crate: one `Pool` for the process, and a `Reservation` that gives its bytes back when it is dropped. **Reserve before you allocate**, in one of four
classes:

| `Class` | Holds |
|---|---|
| `Kept` | decoded columns, segments, caches, aggregations, shared answers |
| `Query` | the tables, states, keys and rows of a question while it runs |
| `Background` | aggregations being built; admitted under three quarters of the limit only |
| `Io` | buffers of decompression, what an import, a save or a refresh holds |

- **Not counted**: the program and its stacks, the model's own objects, the small parts of the package, tables under 256 KiB (`MIN_HELD`), what the allocator keeps. A deployment adds a
  margin for them.
- **The undo steps** are counted from 1 MiB on and take at most 256 MB, and under a limit a quarter of it (16 MiB at least): the oldest go first (`History::trim`, `crates/engine/src/history.rs`). The
  rows that a save of a `.pbix` drops are kept apart, [on the disk](#temporary-files).
- **A command that reads the stored data whole** reserves what it will take before it reads: a redacted copy, which writes the tables as a save does and then cleans and searches what it wrote a range at a time (`Outcome::room`, `redact.rs`; twice its largest dictionary is counted), a project's `cache.abf`. One that only copies it, as a conversion to a
  project, sends it to a temporary file instead (`as_stored`, `convert.rs`). Storage statistics read it as it comes where it does not fit.
- **What is really held** counts too on a server and under the limit that follows the machine (`Watch`): what the process holds beyond what is reserved, past a quarter of the limit,
  takes room of it.
- What grows without being reserved calls `bicraft_mem::fits_in_fact`: the new `DataModel` of a save, a computed column, the texts an expression makes.
- `cargo run --release -p bicraft-engine --example memory_count -- FILE QUERIES.json` shows what each question allocates beside what it reserves. Run it after adding a structure that
  grows with the rows.
- What is not counted right yet: [G750](../history/gaps-done.md#g750-memory-held-while-questions-are-answered-2026-12-24-closed-2027-01-01).

### What happens at the ceiling

A reservation that does not fit goes through these steps:
1. What was freed is given back to the system, if the process holds more than is reserved.
2. The caller's own session drops what it can ([the order](#what-is-dropped-first-and-how-it-comes-back)).
3. The other sessions do the same (`Evictor`). A busy session is not waited for.
4. The question is refused. The error names what needed the memory, how much, and the limit.

Several questions at once share the limit: each may hold what the kept data leave, divided by the questions running (`QueryTicket`). One that was refused while others ran is asked
again **in its turn** (`Pool::first`): it lets go of all it held, waits for its turn, then may hold all that is left while the others share a quarter of it. It is refused for good only
when it would not fit alone, when its time is over, or when its caller left.

A change must respect:
- A refused question leaves nothing reserved, and the session answers the next one.
- Whoever waits holds nothing. If you wait for something another question makes, look at `Pool::first_lacks_room`, and make your own when it says so: two questions must never wait for
  each other.
- Background work never gets memory by eviction, and waits while a question runs.
- Who holds a lock that an `Evictor` needs reserves with `Reservation::try_grow`, which evicts nothing.
- A visual refused for memory or time is asked again later (`REFUSED_FOR`, `preview_answers.rs`): do not keep a refusal for ever.

### What is dropped first, and how it comes back

When the limit refuses something, the row orders of the Data view, the results kept for windows and the storage cache give way first (`State::evict_kept`), then the columns as below,
then the segments.

After each column read and at the end of each evaluation, `enforce` (`crates/engine/src/preview_memory.rs`) holds what is kept under the budget. In this order, until it fits:
1. The dictionaries whose texts were written out.
2. The large results of the storage cache, down to an eighth of the budget. The small ones are what answers a repeated question.
3. The numbers by row that only save time, then the unpacked codes, then the values read from the file.
4. Whole columns.
5. The rest of the storage cache, when the columns in use leave no room for it.

A column in use is never dropped: whoever holds its `Arc` pins it. Among the others (`Memory::eviction_order`), those the last evaluation did not use go first, then the least often
used, then the **most** recently used: a question run again whose columns do not all fit then reads one of them again, not all.

Relationship maps have an eighth of the budget of their own, and secured copies of columns (roles, View as) a quarter. The shared answers have a quarter, and 256 MiB at most.
Aggregations of one fact have a quarter, and 1 GiB at most.

A change must respect: a cache that knows a column by its address must let go of it when the column goes (`Kept::forget`), or it keeps the column alive or serves another one. A new
cache must be counted, and be dropped here.

What has no backup to be read from again (tables loaded by a query, a project's own rows) is not dropped.

### Segments on demand

A column is read segment by segment when its files take more than half of the budget, when its values and codes turn out to be over it, or when the limit refuses it whole
(`Ctx::column_read`, `crates/engine/src/preview.rs`; `column_lazy`, `preview_store_lazy.rs`). It keeps its code table, its values and the statistics of its segments. The segments' data
come from the backup when a scan reaches them.

- `SegCache` (`crates/scan/src/lazy.rs`) keeps segments for the whole session: half of the budget at most, of which an eighth is its own. Segments used again are protected, so one long scan
  does not push them out.
- A segment needed by several threads is read once. One that a scan holds stays alive after its eviction.
- A column read again is another identity, so no segment of an earlier read is ever served.
- **A read that fails is an error.** The segment reads as blanks, `load_failures` counts it, and the evaluation compares the count before and after. Any new caller of a scan must make
  that comparison too.
- A segment over half of the budget, or a dictionary over all of it, is refused before it is read.

### One query's memory

`crates/engine/src/preview_eval_mem.rs` counts what one evaluation holds, against the query's cap and the pool.

- A size known first is reserved first (`Charge`): combinations, value vectors, scan states, masks, sort keys, answer rows.
- A table an expression returns is counted as soon as it is built, and released with its last reference.
- When memory is short the engine takes a slower way to the **same** answer before it refuses: fewer threads (`Engine::scan_threads`), rows routed a window at a time
  (`scan_groups_within`), a `TOPN` that goes block by block through a bounded heap (`grouping_top_blocks`), filters applied before the pairs of a distinct count (`pairs_fit`).
- The row-by-row evaluator reserves its groups and rows as well. It has no way around the limit.
- An evaluation of a quarter of a second or more gives what it freed back to the system when it ends.

### Groupings by ranges

A `TOPN` over a grouping, or an `ORDER BY` cut by `max_rows`, may have more groups than there is room for their states. The groups are then cut into ranges of consecutive numbers,
scanned one range at a time (`grouping_top_ranges`; `scan_groups_range` in `crates/scan/src/lib.rs`), and offered to one bounded heap (`TopSel`,
`crates/engine/src/preview_eval_topn.rs`). A range that does not fit is halved, down to one group.

A change must respect:
- The kernel is chosen for the whole grouping, never for a range. Another kernel could give other bits.
- Sums of doubles are exact and rounded once, so neither the range nor the threads change a bit of them ([engine.md](column-store.md#sums-of-doubles)).
- Every combination is offered once, and ties follow the positions in the whole grouping.
- What needs every group at once (a `SUMMARIZECOLUMNS` returned whole) is not cut: it is refused when it does not fit.

### What the allocator keeps

An allocator keeps freed memory for the next request, thread by thread. On Linux the command line and the app use mimalloc, which gives it back a little later. `bicraft_mem::give_back`
gives back what this thread keeps, `give_back_everywhere` asks the workers too. It is called after long evaluations, when the process holds as much as its limit, and before a refusal.

- A server gives back sooner and by small pages (`keep_little`, `apps/bicraft-cli/src/main.rs`).
- Do not give back after short questions: the system clears each page again, and the next question pays for it.
- Windows and macOS keep their own allocators, which nobody can ask. What stays of ended questions is not held against the next one there (`begin_from_what_stays`).

### What a server holds beyond its limit

The limit counts what is reserved. Reading a very large column passes it for a moment, which depends on the model and not on the limit; without room for it, one thread at a time goes
on (`bicraft_mem::passing`). So a container needs **the limit, half of it again, and 256 MiB**. The Helm charts compute this (`deploy/helm/bicraft/templates/_helpers.tpl`), and so does
the controller (`pod_memory_mib`, `crates/controller/src/config.rs`). `cargo xtask deploy check` holds the chart to the rule, a test of its own the controller. A server that sizes itself applies the same rule the other way round
(`SERVER_BASE`). Change all of them together, with [server-mode.md](server-mode.md) and [kubernetes.md](kubernetes.md#sizing).

What a server gives back first is [the order above](#what-is-dropped-first-and-how-it-comes-back), in the session that asks, then in the others. When nobody asks any more, it gives
back what the allocator keeps (`give_back_memory`).

### Tests of the memory limits

The engine's files are in `crates/engine/src/`: `memory_budget_tests.rs` (small budgets, eviction, segments, the temporary file), `memory_limit_tests.rs`
(refusals, sessions that share, turns), `memory_values_tests.rs` (which questions read a dictionary), `preview_eval_mem_tests.rs` (caps on one question, ranges),
`preview_eval_little_memory_tests.rs` (random models at every limit). Below them: `crates/mem/src/lib.rs`, `crates/scan/src/lazy.rs` and `crates/scan/src/tests.rs`.

A test that needs a limit gives its session **a pool of its own**: the process' limit would reach every other test. Many thresholds are
lower in tests, so that small data take the paths of large ones. The bench differentials (`bench_queries_under_budgets_equal_the_unlimited_answers` and its twin for limits) need local
data, named by `BICRAFT_BUDGET_BENCH`.

## Opening a PBIX

`file.open` (`crates/engine/src/commands.rs`) reads the package, then the model from the backup's `metadata.sqlitedb`, then the report. No column is decoded. The first question indexes
the columns and reads those it needs.

- A stored `DataModel` of 2 MiB or more stays in the file. A smaller one is decompressed whole, and handed to the first question so that it is not decompressed twice
  (`PreviewCache::seed_backup`); it is taken only for the very part it came from.
- A large part that must be read whole is read on several threads, its CRC-32 checked (`crates/opc/src/parread.rs`).
- A deferred part is copied from the file when the package is saved (`Part::bytes`, `Part::reader`). A file that changed meanwhile is an error, never other bytes.

### Only the blocks a query reads

`RangedDataModel` (`crates/xpress9/src/dec_ranges.rs`) decompresses a range of the backup. Each block decodes alone but for the matches that reach back before it. These are followed
back to the bytes they copy, and only those are decoded.

- Decoded blocks are kept until the question ends, within a bound, then dropped (`forget_blocks`).
- Where blocks lead back to others, as in the files Power BI Desktop writes, one column leads to the blocks of those before it, and the next column to the same ones. Those are kept from one question to the
  next: 128 MB at most, and a thirty-second of the memory there is. They count with what the session keeps, and go first when memory is short.
- A long range goes piece by piece: a large dictionary is not held twice.
- Whatever this decoder cannot vouch for goes to the reference decoder, which reads the part whole and gives the error.
- A damaged or hostile part gives an error or its true bytes, never a panic (`package_ranges` in `fuzz/`).
- `BICRAFT_SMALL_BLOCKS=1` writes files that say where their blocks are. It stays off until
  [G990](../gaps-open.md#g990-files-that-say-where-their-blocks-are-to-be-opened-in-desktop-2026-12-28) is closed.

### Checking the file beside the answer

A block does not say that its bytes are damaged: the package has one CRC-32 for the whole part. `FilePart` (`crates/engine/src/preview_store_part.rs`) takes the CRC-32 of every piece
of 64 KiB it reads, while a thread reads the others. All together must give the package's. `BICRAFT_CHECK_LATER` says what an answer waits for:

| Value | An answer waits for |
|---|---|
| `known,read` (the default) | only what it read, when one of the two below holds; else the whole part |
| `known` | only what it read, if this user's sessions checked the same file before ([Files already checked](#files-already-checked)) |
| `read` | only what it read, if every block it read carries its own checksum, as those BIcraft writes do |
| `0` | the whole part, always |
| `1` | nothing: bytes damaged on the disk could give a wrong value in the first seconds. Off for that reason |

A change must respect:
- The wait is at the **end** of the evaluation (`State::settle_later`, `State::settled`). Columns are decoded and scanned meanwhile, but no answer leaves before it. When the part is
  found wrong, all that was made of it goes and every question gets the error.
- Whatever is written to a file waits for the whole check: a save, a refresh, a backup moved to a temporary file.
- A file changed by another program is an error: its size and time are compared after each read.
- After a save, the store reads the part where it now is (`rebind`).

Tests: `open_seed_tests.rs`, and those of `preview_store_part.rs` (damage, changes, waits).

### What a first answer reads

- **The first page.** Once the report is read, the blocks of the columns its first page names are decompressed ahead, and dropped after five seconds if nobody asks
  (`preview_first_page.rs`).
- **The columns of a question** are decompressed together, then made side by side (`read_together`, `preview_eval_readied.rs`). Under a limit, only for what a quarter of the budget
  holds.
- **A list of a few rows** reads the columns it only shows in those rows (`preview_store_fewrows.rs`, `crates/vertipaq/src/rowids.rs`), 1,024 rows at most. No code is made for them.
- **A relationship between texts** is taken from the index in the backup (`preview_store_joins.rs`). It holds only for columns of this backup and for the language its model had; else
  the keys are matched.
- **A few texts** of a large column are looked for in the file, without the table that finds any text (`preview_store_sought.rs`, `MOST`).

### The backup under a limit

Under a budget or a limit that somebody set, the backup goes to a temporary file, and columns are read from it by position.

- `file.open` decompresses the part as a stream straight to that file (`VertipaqStore::open_streamed`, `crates/xpress9/src/stream.rs`). Neither the part nor the backup is whole in
  memory. When even its buffers do not fit, a slower decoder with one window takes over (`decompress_datamodel_into_lean`).
- A budget set after the opening moves the backup then (`VertipaqStore::spill`). Every clone of the store follows.
- If the file cannot be written, the backup stays in memory and `dax.memory` says why.
- Under the limit that follows the machine this happens only to a project's `cache.abf` over an eighth of the budget (`Memory::spills`): a `DataModel` left compressed holds less and
  opens at once.

The package may not be mapped in memory: that needs `unsafe` code, which the workspace forbids.

## Writing large tables

A save that adds or changes rows, and a refresh, load each table into coded columns and encode them from their codes (`crates/engine/src/pbix_struct.rs`, `refresh_pbix.rs`,
`crates/pbix/src/structural.rs`). No table is held as one value for each cell.

- **Load.** CSV, Parquet and other files that can be read by chunks are typed and coded a chunk at a time (`bicraft_data::load_m_chunked`). Partitions are joined by `JoinedColumn`:
  texts that never repeat stay where they were read, and values that come back from one partition to another are told apart together, on every thread.
- **Calculated tables and columns** are held by their codes too: [below](#columns-computed-in-the-session).
- **Rows held** of a database (`crates/engine/src/fetched.rs`) are made into a save's own columns some at a time, encoded and let go of before the next ones (`held_by_turns`).
- **Encode.** A table is encoded once its rows are there, and lets go of them while the others load (`DataModelEditor::encode_table`, `crates/pbix/src/structural/early.rs`). What the
  write asks for again stays: the unique end of a relationship, the levels of a hierarchy, a column another is sorted by. A column of several partitions gets its dictionary once and its
  segments partition by partition.
- **Set aside.** Past the first 128 MiB of new files (`HELD_FILES`), they go to a temporary file (`SetAside`, `crates/env/src/aside.rs`), and so does a large new part. A disk that
  takes no more leaves them in memory. Where that folder is itself in memory (`tmpfs`), the save and the refresh say so, and name `BICRAFT_SPILL_DIR`.
- **What moved.** Files behind a table of another size are not compressed again: their compressed chunks are copied to their new place ([xpress9.md](../formats/xpress9.md), §6.1.1).
- **Memory.** `WriteMemory` (`crates/engine/src/write_memory.rs`) reserves each step before it: reading the stored part, rows as they come, encoding, the new part. What does not fit is
  refused, naming the table and the limit, before anything is written.
- **Tables at once.** Under a limit another table starts only while half of the limit is free. One refused beside others loads again alone (`run_within`, `refresh_parallel.rs`).
- **Rows.** `bicraft_vertipaq::MAX_TABLE_ROWS`, just under two billion for each table.

A change must respect:
- The files are the same **to the byte** whichever way the rows came, on every system and with any number of threads.
- What was written is read back and compared before the file replaces the old one.
- A text column is stored once by the comparison of the model's language (`CodedColumn::canonicalize`). Nothing read from a file may say that this was done.
- The replacement is atomic, and a file changed by another program is not overwritten: [recovery](recovery.md), [several programs](several-programs.md).

What a metadata save leaves in place is in [pbix-package.md](../formats/pbix-package.md). Tests: `pbix_struct_tests.rs`, `refresh_pbix_tests.rs`,
`crates/pbix/tests/structural_synthetic.rs`. Left to do: [G438](../gaps-open.md#g438-a-save-and-a-refresh-hold-the-whole-datamodel-2026-12-23).

### Columns computed in the session

A calculated column or table is evaluated by the [plan by blocks](engine.md), then goes to the write as a loaded one does: a `CodedColumn`, never a value for each cell.

- **`RowValues::into_coded`** (`preview_eval_batch_callers.rs`) makes the column. What the plan holds by codes, of few values, keeps them. The rest is numbered row by row by `ComputedRows` (`computed_rows.rs`), where numbers and texts are read where they are.
- **The type asked for** goes with it: in a column of decimal numbers, whole ones and amounts are made decimal as they come, for a column of several kinds is held as cells. `CodedColumn::turn_into` changes the kind of a column's numbers without listing them (`pbix_struct.rs`, `coerce_typed`).
- **Memory.** What the column takes as it grows is reserved in the process' pool, and looked at beside what the process really holds (`fits_in_fact`). Texts made by an expression look at it too, as they come and before they are numbered (`preview_eval_batch_text.rs`).
- Try a change on a small machine: the operations `column` and `table` of `cargo xtask small-machine`.

## BIcraft's own data snapshot

A refresh of a project writes its rows to `<Name>.SemanticModel/.pbi/bicraft-data.bin` (`crates/data/src/store.rs`, `crates/engine/src/refresh.rs`). BIcraft never writes `cache.abf` in
a refresh, and Power BI Desktop never reads this file.

- The format is versioned: pieces of 65,536 rows of one column, each compressed by itself, which several threads write and read at once (`crates/data/src/store/pieces.rs`). Its layout is in
  [data-sources.md](../formats/data-sources.md#bicraft-data-snapshot-bicraft_datastore). Version 1 is read still; an unknown one is refused: refresh again.
- Columns are coded in memory. The evaluator takes each one when it is first asked for, and what the file gave goes then (`OwnRows`, `preview_own_rows.rs`): no row is held twice.
- Whether these rows or those of `cache.abf` are shown is decided in one place, `crates/engine/src/newest_rows.rs`.
- The file is the project's data, not a cache. It is private to the user, kept out of Git by a line in `.gitignore`, and removed by `model.forget_data` (`kept_data.rs`).

Tests: `kept_data_tests.rs`, `kept_rows_tests.rs`, and the `data_snapshot` fuzz target.

## Aggregations: building and keeping

An aggregation is a small table grouped from a large one, for what the report shows. How they are chosen and used is in [engine.md](engine.md). `crates/engine/src/preview_eval_aggs.rs`
builds them.

- **Never on a question's path.** A question over a table of 100,000 rows or more (`MIN_FACT_ROWS`) that has none only notes it. A background `Job` builds them once the session has
  been idle for 200 ms (`IDLE_MS`), and stops between scans when a question comes.
- After `model.refresh` the job starts by itself. A job whose data, model or report changed is cancelled, and its result never used.
- They hold a quarter of the budget at most, and 1 GiB for one fact. A build refused for memory is dropped.
- New data or a model edit drops them all. A report edit keeps those the new plan selects again.
- `dax.clear_cache` keeps them: they are data. They are never written into the user's files.

Off with `BICRAFT_AGGREGATIONS=0`, or `dax.aggregations {"enabled": false}` for a session. `BICRAFT_AGG_MIN_ROWS` sets the least rows, `BICRAFT_AGG_THREADS` the
threads of a job, `BICRAFT_AGG_EAGER=0` stops the start after a refresh, and `BICRAFT_AGG_SYNC=1` builds in the foreground, for tests.

Tests: `preview_eval_aggs_tests.rs` (`background_work_is_free_without_aggregations` guards the cost when there are none).

## What is kept on this computer

Five kinds of files stay between two sessions of a user. `crates/engine/src/kept_here.rs` says for all of them where, how much and how long, and is the command `view.kept`; the window
has it in **File › Options › Global › Kept on this computer**.

| `kind` | Holds | Folder | Variable | Written by |
|---|---|---|---|---|
| `tables` | rows loaded from local files | `tables` | `BICRAFT_TABLE_CACHE` | `preview_kept.rs` |
| `aggregations` | aggregations, and facts of whole columns | `aggregations` | `BICRAFT_AGG_CACHE` | `preview_eval_aggs_disk.rs`, `preview_facts.rs` |
| `last_state` | what a window on a report last showed | `last-state` | `BICRAFT_LAST_STATE` | `preview_last.rs` |
| `checked_files` | checksums of files found right | `checked-files` | `BICRAFT_CHECKED_FILES` | `preview_store_known.rs` |
| `refreshes` | which files the tables of a refreshed `.pbix` were read from: paths and a fingerprint a table, no row ([when they serve](../formats/data-sources.md#cache-between-refreshes-g126-cratesenginesrcrefresh_cachers)) | `refreshes` | `BICRAFT_REFRESH_CACHE` | `refresh_kept.rs` |

Other files of the user are not caches, and nothing here removes them: settings and sign-ins (`Folder::Config`) and the recovery journals (`Folder::State`, [recovery.md](recovery.md)).
`view.kept` tells their size all the same, with the rows the open project keeps beside it, each with the command that removes it (`elsewhere`). It needs no open file.
`crates/env/src/lib.rs` has the folders of each system.

### Where, and when nothing is kept

The folders are in the user's cache folder: `%LOCALAPPDATA%\bicraft` on Windows, `~/Library/Caches/BIcraft` on macOS, `$XDG_CACHE_HOME/bicraft` or `~/.cache/bicraft` elsewhere. A
kind's variable names another folder, or `off`.

Nothing is kept:
- when the user turned the kind off, which also removes what there was;
- in a portable copy, on a server, or when the folder is inside a Git repository, unless the variable names a folder;
- for tables, last states and what refreshes read, on a server in any case.

On Linux and macOS folders and files are for their owner only. **A folder others may write in is not read** (`private`): it could hold answers that no session of this user made. The
user's own folder is closed to others and emptied first.

### How much, and for how long

- 8 GiB for all of them together, or `view.kept {limit_mb}`, or `BICRAFT_KEPT_MAX_MB`, which goes first. A kind may have a smaller limit: its variable followed by `_MAX_MB`. Past a limit,
  what was used longest ago goes. Reading a file is using it.
- A file not used for 30 days goes. What a stopped writer left goes after a day.
- **A file does not outlive what it came from.** It begins with the paths of its sources, and goes once one of them is gone or closed to this user (`Home::sweep`). A record of a
  checked file has no path in it and goes with its age.
- A drive, a share or a server that does not answer says nothing: the file stays.
- The sweep runs once in the life of the program, on a thread nobody waits for, and again with `model.forget_data`.

Tests: `kept_here_tests.rs`.

### Tables kept between sessions

A project without stored data gets its rows from its queries. `crates/engine/src/preview_kept.rs` keeps the rows of tables read from **local files**, once the visuals have them.

- **Same rows?** The name of the file is a SHA-256 of the table's definition, the options and this very build of BIcraft. The file holds a SHA-256 of the **content** of every source,
  computed again before any row is given. A file rewritten with the same size and time is seen.
- **Never kept**: a query that read a connector, the clock, random numbers, a missing file or access times; a source modified less than two seconds before the load, or during it; a
  load that failed; anything on a server.
- **Only what is worth it** (`worth_it`): the load took half a second, and three times what reading the rows back would.
- It holds rows and the paths of sources, no query text, parameter or credential.
- The columns are in the file as they are in the store (`preview_kept_columns.rs`).

`BICRAFT_TABLE_READ_BACK=1` has every loaded table written and read back at once, for tests. Tests: `preview_kept_tests.rs`.

### Aggregations kept between sessions

One file for each fact (`crates/engine/src/preview_eval_aggs_disk.rs`). A background job plans as usual, takes from the file what the plan selects, and builds the rest.

- **Same data?** The name is made of the data's identity (size and CRC-32 of the `DataModel`, or sizes, times and marks of a project's data files), the model's structure without its
  measures, the fact and BIcraft's version.
- **Never kept**: data without such an identity, and those of a model with a table or column computed in the session. That one depends on measures and on the day, which the key does
  not say.
- Writing the file removes those made of what the same sources held before.
- The facts of whole columns (`preview_facts.rs`) are in a small file beside it, under the same rules.

### The last state of a report

A window opens on what the report last showed, while its data load (`crates/engine/src/preview_last.rs`). Then every visual is evaluated and replaces what was kept.

- **Kept**: the page, slicers and filters, and the answers already in memory for that state. Nothing is evaluated to be kept. The first item of a slicer that must
  have one is kept too. It is written two seconds after the last request (0.3 s in `bicraft-cli view`) and when the window closes, never while there are unsaved edits.
- **Given only if it is still the answer**: its key covers the data, the whole model, the visual, its filters, the theme, the languages, this build, and the day when something reads
  the day.
- **Never kept nor given**: answers under roles or View as, of a DirectQuery table, of rows loaded or edited in the session, of a visual that reads the time, a random number or the
  user; errors.
- **Only a window sees them** (`SnapshotLimits::last_state`), and each says so (`data.kept`). A command, a render, an export or an MCP tool must never give a kept value.
- An answer is written only once the whole file was checked, whatever `BICRAFT_CHECK_LATER` says.
- 8 MiB of text for a report at most (`MAX_TEXT`); what does not fit is left out.

Tests: `preview_last_tests.rs`.

### Files already checked

When a file was read whole and found right, `crates/engine/src/preview_store_known.rs` keeps the CRC-32 of each piece of its `DataModel` and where its blocks are. The next opening
compares each piece it reads, answers, and checks the whole again behind.

- The record is of one file in one state: its length, its time and the system's own mark. Its path is only in a digest.
- A record that is damaged, of another file, or in a folder others may write in says nothing: the file is checked first.
- One whose file gave another piece is removed.

### Changing a kept file

- **Change the form, change its number.** Each file begins with a `MAGIC` that ends with a version. An older file is refused without an error and made again. There is no conversion.
- **Everything an answer depends on is in the key.** If you make a kept thing depend on something new, add it, or do not keep the thing.
- **Read as hostile input.** Check each count against the bytes left before allocating, each code against its dictionary, and a checksum of the whole (`crc_file`, or a SHA-256) before
  anything is used. A file that does not match is removed.
- **Written whole, under a temporary name of its own, then renamed.** Two windows may write the same file at once. Use `bicraft_env::files::replace_private`, or `Place::put` for the
  aggregations. Call `Home::ready` before and `Home::tidy` after.
- **Say where it came from** at the start of the file, so that the sweep can remove it (`Kind::sources`).
- **Mark it used** (`used`) when it was read, or it will be the first to go.
- A new kind is a new `Kind`: then the limit, the setting, the sweep and `view.kept` know it.
- `kept_files` in `fuzz/` reads these files: add the new form to it (`crates/engine/src/preview_fuzz.rs`).

## Temporary files

| What | Where | Goes |
|---|---|---|
| The backup under a limit (`SpillFile`) | `BICRAFT_SPILL_DIR` | with the last store that reads it |
| New files and the new part of a save, rows of a refresh, rows of a query step (`SetAside`) | `BICRAFT_SPILL_DIR` | with the write or the step |
| Rows that Undo still needs after a save of a `.pbix` dropped them (`Deferred::outliving`, `crates/opc`) | Linux and macOS: the file the save replaced, kept open. Windows, or data held in memory past what Undo may hold: a copy in `BICRAFT_SPILL_DIR` | with the last step that needs them; past 32 GB in all, the oldest |
| Scripts and other work in a folder (`Scratch`, `crates/env/src/scratch.rs`) | the system's temporary folder | with its guard; a later run removes what a killed one left |

`bicraft_env::aside::unnamed` makes the first two. On Unix the file has no name as soon as it is made; Windows deletes it when it closes. So nothing stays, whatever ends the process.
Pieces set aside have a checksum, compared when they are read back. The data of a file of 2 MB or more stays in the file, which a save replaces: whoever needs the former one later asks `outliving` for it just before the
file is replaced (`history::outliving`).

A change must respect: temporary files come from these guards, in tests too (`cargo xtask temp-dirs`). The `spill.sizeLimit` of a deployment must hold the decompressed backup of the
largest model.

The story and the measures: [history](../history/beyond-ram.md)  
The story and the measures: [history](../history/storage-engine.md)
