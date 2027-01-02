# The cuts of the engine's loops

Every size that decides where a loop is cut (tasks, blocks, segments, groups) or which way is taken (listed or marked, sorted or counted, in memory at once or by windows, on which vectors), as of 2026-12-28 ([G919](gaps-done.md#g919-bounds-of-the-parallel-loops-and-of-the-scans-that-no-random-comparison-of-the-engine-crosses-2026-12-27-closed-2027-01-01)).
How the tests draw them, what is asked and what was found: [storage-engine.md](storage-engine.md#the-cuts-drawn-at-random-2026-12-28-g919).

- **Size**: in every program (2^n where it is large). What it decides is the first sentence of its comment in the code; none: it is said with the constant before it.
- **Before**: `yes` where random questions of at most 400 rows could be on both sides of it, at one size for all of them; `own tests` where only the tests of its own crate had it lower; `no` otherwise.
- **After**: `yes, by name` where a test of its own asks on both sides of it (`preview_eval_batch_limits_tests.rs`); `yes` where the questions of the gate are asked with other sizes; `at night` where only the longer runs reach it; `plain loops` where only the kernels' comparisons with plain loops do; `no` where nothing drew it yet, though it can be.

| Cut | Size | What it decides | Before | After |
|---|---|---|---|---|
| **`crates/engine/src/preview_eval_batch_asread.rs`** | | | | |
| `batch::asread::LEAST_READ` | 131,072 | Fewest rows of a column read so | yes | yes |
| `batch::asread::ROWS_A_CELL` | 16 | Rows for each cell, fewest | yes | yes |
| `batch::asread::MOST_CELLS` | 1,048,576 |  | no | yes |
| `batch::asread::MOST_TIMES` | 8 | The times one question reads a column so | yes | yes |
| **`crates/engine/src/preview_eval_batch_bridge.rs`** | | | | |
| `batch::bridge::FEW_CELLS` | 16 | Filter contexts asked one at a time rather than listing every member the keys of a relationship lead to | yes | yes |
| `batch::bridge::FEW_VALUES` | 64 | Different values of conditions that are each a scan rather than a join | yes | yes |
| `batch::bridge::FEWEST_VALUES` | 2 | Those whose scans cost less than one that groups by the column compared too | yes | yes |
| **`crates/engine/src/preview_eval_batch_cells.rs`** | | | | |
| `batch::cells::COMBINED` | 65,536 | Combinations of values of columns that a pass over the rows of a table counts, and rows of the table for each row that asks | no | yes |
| `batch::cells::COMBINED_FROM` | 4,096 |  | yes | yes |
| **`crates/engine/src/preview_eval_batch_classes.rs`** | | | | |
| `batch::classes::MOST` | 16,384 | Most different values of a task, and of all of them | yes | yes |
| `batch::classes::THROUGH` | 4,096 | Most different values that a column is read through | yes | at night |
| `batch::classes::BEGINNINGS` | 1,024 | Most different beginnings of the texts of a task that are looked at in place of the texts | yes | yes |
| **`crates/engine/src/preview_eval_batch_cols.rs`** | | | | |
| `batch::cols::TASK` | 32,768 | Rows of a task | yes | yes |
| `batch::cols::PARTS` | 32 | Parts the keys of a grouping are dealt out to | yes | yes |
| `batch::cols::SAMPLE` | 512 | Texts of a sample that tell whether many are the same | no | yes |
| `batch::cols::OWN_TABLE` | 65,536 | Keys for which each task has a table of its own | no | yes |
| **`crates/engine/src/preview_eval_batch_errors.rs`** | | | | |
| `batch::errors::FIRST_ROWS` | 262,144 | Rows of a column whose errors are all kept | yes | yes |
| `batch::errors::KEPT` | 64 |  | yes | yes |
| **`crates/engine/src/preview_eval_batch_expressions.rs`** | | | | |
| `batch::expressions::FEW_TEXTS` | 65,536 | A text column of at most so many values is read by a function in no time, whatever the rows are | yes | yes |
| **`crates/engine/src/preview_eval_batch_filters.rs`** | | | | |
| `batch::filters::FEW_ROWS` | 16 | Rows of a table for each row of a frame, from which the frame's rows are compared with the table's by their limits rather than sorted among them | yes | yes |
| **`crates/engine/src/preview_eval_batch_firsts.rs`** | | | | |
| `batch::firsts::LEAST` | 4,096 | Fewest rows whose groups are added up as they are told apart | yes | yes |
| `batch::firsts::PLACES` | 524,288 | Groups the columns could make up to which a scan has a place for each | yes | yes |
| `batch::firsts::ROWS_PER_GROUP` | 4 | Rows for each such group past which it has one too | yes | yes |
| `batch::firsts::FEW_TEXTS` | 4,096 | Texts whose order is made to tell apart groups that tie | yes | yes |
| **`crates/engine/src/preview_eval_batch_group.rs`** | | | | |
| `batch::group::FEW_COMPARED` | 256 | Values of a column by which a scan groups in less time than a pass compares each row | yes | yes |
| `batch::group::FEW_OF` | 16 | Values of a column for each row read, from which these are read one by one | yes | yes |
| **`crates/engine/src/preview_eval_batch_items.rs`** | | | | |
| `batch::items::DEEP` | 4 | How deep a measure is when its values are kept by what their frame holds, in how many rows at most, and how many of them | yes | at night |
| `batch::items::FEW_ROWS` | 64 |  | yes | yes |
| `batch::items::MOST_KEPT` | 32,768 |  | no | yes |
| **`crates/engine/src/preview_eval_batch_kept.rs`** | | | | |
| `batch::kept::TOGETHER` | 65,536 | Values looked at in one task | no | yes |
| `batch::kept::MEMBERS` | 256 | Members asked about, fewest, for the keys of the facts to be read rather than their rows counted | yes | yes |
| `batch::kept::SHARED` | 4,096 | Values, all columns together, that the sums of one shared scan look up at most | no | yes |
| `batch::kept::MANY_DAYS` | 65,536 | Groups by day of a scan that several periods are added up from, at most | no | at night |
| `batch::kept::CARD_PERIODS` | 2 | Periods beside a number from which, in a card or under a filter on the calendar, one scan by day costs less than theirs | yes | at night |
| `batch::kept::FEWER_THAN_ROWS` | 16 | Rows for each of these groups, at least | yes | at night |
| **`crates/engine/src/preview_eval_batch_lists.rs`** | | | | |
| `batch::lists::FEW_GROUPS` | 65,536 | Groups of values gone through for several lists, whatever the rows | no | yes |
| `batch::lists::APART` | 512 | Most lists each given to the store as a filter of its own | no | yes |
| `batch::lists::JUDGED` | 2^24 | Most values judged for the lists that conditions are | no | yes |
| `batch::lists::MARKED` | 32 | Places of a list for one of its column's values past which they are marked, not sorted | yes | yes |
| **`crates/engine/src/preview_eval_batch_lists_store.rs`** | | | | |
| `batch::lists_store::LOOKED` | 4 | Groups looked for by their codes in the time one is listed and sorted | yes | yes |
| `batch::lists_store::FEW_LISTED` | 64 | Places of a list that each combination looks for in less time than it is numbered | yes | yes |
| `batch::lists_store::CACHED` | 65,536 | Groups of a scan by each listed value that a processor's cache holds | yes | yes |
| `batch::lists_store::DAY_GROUPS` | 16 | Rows for each group of a scan by day from which the days nobody asked for yet are kept too | yes | yes |
| **`crates/engine/src/preview_eval_batch_members_store.rs`** | | | | |
| `batch::members_store::MOST_HELD` | 2^24 | Groups of the scans that the cells are made of, together | no | yes |
| `batch::members_store::ONE_BY_ONE` | 2^24 | Places of the lists of the cells, together, past which they are numbered in their order and not read one by one | no | yes |
| `batch::members_store::WORDS_A_ROW` | 64 | Words of members gone through for each row of the table | yes | yes |
| `batch::members_store::MOST_APART` | 256 | Different cells of the filters that the members' numbers have too, at most | yes | yes |
| `batch::members_store::FEW_WORDS` | 2^28 | Words gone through however few the rows | no | yes |
| **`crates/engine/src/preview_eval_batch_met.rs`** | | | | |
| `batch::met::PAIRS` | 4,096 | Pairs of a cell and a member from which those the facts hold are looked for | yes | yes |
| `batch::met::MANY_ROWS` | 131,072 | Rows of the facts from which they are looked for however few the pairs | no | yes |
| **`crates/engine/src/preview_eval_batch_onepass.rs`** | | | | |
| `batch::onepass::LEAST` | 4,096 | Fewest rows read so | yes | yes |
| `batch::onepass::RAW_CELLS` | 4,096 | Cells told by the codes of the columns as they are, and most cells for each row | yes | yes |
| `batch::onepass::ROWS_A_CELL` | 16 |  | yes | yes |
| `batch::onepass::MOST_CELLS` | 1,048,576 |  | no | yes |
| `batch::onepass::SAMPLE` | 1,024 | Values of a sample that tells whether an expression has few | yes | yes |
| `batch::onepass::SETS` | 4,096 | Rows of a sample that tells whether several columns have the same values together again | yes | at night |
| **`crates/engine/src/preview_eval_batch_over.rs`** | | | | |
| `batch::over::TOGETHER` | 4,194,304 | Rows of tables read together by a function of numbers, between two looks at what stops the query | no | yes, by name |
| **`crates/engine/src/preview_eval_batch_pages.rs`** | | | | |
| `batch::pages::ROWS_PER_FEW` | 16 | Rows of a table for each one whose columns are read alone, fewest | yes | yes |
| `batch::pages::FEW_TEXTS` | 4,096 | Different texts whose order is made whole, rather than looked through for the first ones | yes | yes |
| **`crates/engine/src/preview_eval_batch_parts.rs`** | | | | |
| `batch::parts::TOGETHER` | 3 | Most parts read together, and most values they may have together | yes | yes |
| `batch::parts::VALUES` | 131,072 |  | no | yes |
| **`crates/engine/src/preview_eval_batch_places.rs`** | | | | |
| `batch::places::GROUPS` | 1 | Most groups of the scan for each row of its table | yes | yes |
| `batch::places::FEW_GROUPS` | 65,536 | Groups made whatever the rows | no | yes |
| **`crates/engine/src/preview_eval_batch_plan.rs`** | | | | |
| `batch::plan::SHARED` | 32,768 | How many expressions are translated for a question before each measure is translated once, whoever reads it | no | yes |
| `batch::plan::NESTED` | 8 | How many measures deep one is translated once, whoever reads it | yes | yes |
| `batch::plan::MOST_READ` | 1,048,576 | Most expressions translated for a question, past which it is refused | no | yes, by name |
| `batch::plan::LONG` | 64 | The most operands of a chain that are each an operator over those before | yes | yes |
| **`crates/engine/src/preview_eval_batch_refer.rs`** | | | | |
| `batch::refer::REFERRED` | 65,536 | Most measures translated with all that items make of them, past which a question is refused | no | yes, by name |
| `batch::refer::CHOSEN` | 2 | How many `FIRSTNONBLANK` one in another tell the error of the value they choose alone | yes | yes |
| **`crates/engine/src/preview_eval_batch_rows.rs`** | | | | |
| `batch::rows::KINDS` | 16 | Kinds of rows without a match that are followed together rather than each asked | no | yes, by name |
| **`crates/engine/src/preview_eval_batch_run.rs`** | | | | |
| `batch::run::IN_ORDER` | 4,096 | Most rows of an answer that are put in the order the evaluator gives them | no | yes |
| `batch::run::MOST_AT_ONCE` | 2^24 | Most rows of a join whose cells can be dealt with a part at a time | no | yes |
| `batch::run::REMEMBERED` | 32 | Most things remembered of each kind | yes | yes |
| **`crates/engine/src/preview_eval_batch_shared.rs`** | | | | |
| `batch::shared::MANY_GROUPS` | 65,536 | Groups of a scan that several values are added up from, at most | no | at night |
| `batch::shared::FEWER_THAN_ROWS` | 16 | Rows for each of these groups, at least | yes | at night |
| `batch::shared::MOST_DAYS` | 2,097,152 | Days of all the cells looked for, at most | no | at night |
| `batch::shared::ROWS_A_DAY` | 4 | Rows of the facts for each of these days, from which knowing them costs less than the reading it spares | yes | at night |
| **`crates/engine/src/preview_eval_batch_standing.rs`** | | | | |
| `batch::standing::COUNTS_PER_ROW` | 2 | Counts of the rows of each value in each cell, for each row | yes | yes |
| `batch::standing::FEW_COUNTS` | 65,536 | Counts made whatever the rows | yes | yes |
| `batch::standing::FEW_PLACES` | 8 | Different places of a percentile for each of which the store is asked by itself, where it does not give its groups | yes | yes |
| `batch::standing::MANY_KEYS` | 16,384 | Rows, with those that ask, from which places are told of all of them at once | yes | yes |
| `batch::standing::COUNTERS` | 524,288 | Counters of the rows of each value in each cell | yes | yes |
| `batch::standing::ROWS_PER_COUNTER` | 8 | Rows, fewest, for each counter | yes | yes |
| `batch::standing::LOOKED` | 64 | Rows that tie with the last of a page, looked at first | yes | yes |
| `batch::standing::ASKS_A_CELL` | 4 | Rows asking of each cell, on average, up to which its values are read for each rather than put in order once | yes | at night |
| `batch::standing::MARKED` | 64 | Keys between two marks | yes | yes |
| `batch::standing::SAMPLE` | 8,192 | Numbers looked at to know about where a place is among many | yes | no |
| `batch::standing::MANY_ROWS` | 131,072 | Rows from which lists are made on every thread | yes | yes |
| **`crates/engine/src/preview_eval_batch_stream.rs`** | | | | |
| `batch::stream::PLACES` | 4 | Places in the table from a row's group to its cells, for each row of the table read | yes | yes |
| `batch::stream::FEW_PLACES` | 1,048,576 | Places whatever the rows | no | at night |
| `batch::stream::MANY_PLACES` | 2^24 | Places up to which each row may have `MORE` of them | no | yes |
| `batch::stream::MORE` | 16 | Places for each row while they are not many | yes | at night |
| `batch::stream::COMBINED` | 4,194,304 | Combinations of values of the columns read that are counted rather than read one row after the other, and rows for each | no | yes |
| `batch::stream::ROWS_A_COMBINATION` | 8 |  | yes | at night |
| `batch::stream::TOGETHER` | 1,024 | Pairs given to the sums together | no | at night |
| **`crates/engine/src/preview_eval_batch_tables.rs`** | | | | |
| `batch::tables::FEW_PAIRS` | 1,048,576 | Pairs of a row and a cell up to which the values of a column in each cell are read from the rows it sees | no | yes |
| `batch::tables::OWN_VALUES` | 2 | Rows of a value under which they are read as if each had its own | yes | yes |
| **`crates/engine/src/preview_eval_batch_text.rs`** | | | | |
| `batch::text::LEAST` | 2,048 |  | yes | yes |
| `batch::text::ENOUGH` | 2 | Operations that one after the other would each make a column that the next one alone reads | yes | yes |
| `batch::text::SAMPLE` | 4,096 | Rows of a sample that tells whether the values come again together | yes | yes |
| `batch::text::NEAR` | 65,536 | Whole numbers so near one another are numbered by where they are | no | yes |
| `batch::text::FEW` | 4,096 | Values under which numbers are left as they are | yes | yes |
| **`crates/engine/src/preview_eval_batch_window.rs`** | | | | |
| `batch::window::PAIRED` | 16 | Widest relation of which pairs of columns are tried to tell equal rows apart, as in the evaluator | yes | yes |
| `batch::window::ROWS_PER_PART` | 16 | Rows, fewest, for each part there may be, for parts to be told by the codes of their columns as they are | yes | yes |
| **`crates/engine/src/preview_eval_blocks.rs`** | | | | |
| `blocks::CHUNK` | 65,536 | Rows of a task | no | yes |
| `blocks::HELD_ROWS` | 16,384 | Rows of a task whose values are held, waiting to be added in order | yes | yes |
| `blocks::WINDOW` | 64 | Tasks whose values are held at once | yes | yes |
| `blocks::FEW_CELLS` | 256 | Most cells each task adds for itself first | yes | yes |
| `blocks::MIN_ROWS` | 4,096 | Fewest rows evaluated this way | yes | yes |
| `blocks::ROWS_PER_COMBO` | 128 | Rows per combination of values that make evaluating a body once for each, weighed by its rows, cost less than evaluating it by blocks in every row… | yes | yes |
| `blocks::ROWS_PER_COMBO_OF_A_CELL` | 32 | The same for one cell, each combination of which is weighed once | yes | yes |
| `blocks::ROWS_PER_JUDGED` | 16 | Rows each thread computes on vectors while one judges a value, about | yes | yes |
| `blocks::FEW_PART_VALUES` | 65,536 | Values of a column up to which a part of the expression is evaluated for each, whatever the rows asked for | yes | yes |
| `blocks::MAX_PARTS` | 64 | Most parts whose values the programs of an evaluation share | yes | yes |
| `blocks::MAX_SHARED` | 8 | Most columns whose values the programs of an evaluation share, and most values of one | yes | yes |
| `blocks::MAX_SHARED_VALUES` | 1,048,576 |  | no | yes |
| `blocks::SCATTERED` | 2,097,152 | Cells whose sums no cache holds | no | yes |
| `blocks::MAX_CELLS` | 1,048,576 | Most cells computed together | no | yes |
| **`crates/engine/src/preview_eval_blocks_held.rs`** | | | | |
| `blocks_held::FROM` | 131,072 | Fewest values of a column held so | yes | yes |
| `blocks_held::ROWS_A_VALUE` | 32 | Most rows for each value | yes | yes |
| **`crates/engine/src/preview_eval_blocks_placed.rs`** | | | | |
| `blocks_placed::ROWS_A_CELL` | 256 | Rows of a cell, on average, below which cells are put in order one by one instead | yes | at night |
| `blocks_placed::STRETCHES` | 1,024 | Stretches of rows whose values say about where a place is, and the rows of each | yes | yes |
| `blocks_placed::STRETCH` | 128 |  | yes | yes |
| `blocks_placed::TELL` | 64 | Fewest rows of a cell met there for them to say it | yes | yes |
| **`crates/engine/src/preview_eval_fewrows.rs`** | | | | |
| `fewrows::LOOKED_UP` | 4,096 | Codes looked up by one task | no | yes |
| `fewrows::SHARED` | 65,536 | Codes copied by one task | no | no |
| **`crates/engine/src/preview_eval_keyed.rs`** | | | | |
| `keyed::CHUNK` | 65,536 | Rows of a task and of a block | no | yes |
| **`crates/engine/src/preview_eval_members.rs`** | | | | |
| `members::TASK` | 65,536 | Members compared in a task | no | yes |
| **`crates/engine/src/preview_eval_once.rs`** | | | | |
| `once::MANY_ROWS` | 64 | Rows per distinct value of the condition's columns from which the condition is evaluated once per combination of them instead… | yes | yes |
| `once::CHUNK` | 65,536 | Rows per task of `select` | no | yes |
| **`crates/engine/src/preview_eval_over.rs`** | | | | |
| `over::BLOCK` | 524,288 | Rows evaluated at a time | no | yes |
| `over::SMALL` | 4,096 | Rows of a table iterated alone up to which its scans are grouped by its filters' columns too | yes | yes |
| `over::MIN_LISTED` | 4 | Cells from which the values each lists are read from one scan of all of them | yes | yes |
| `over::MANY_GROUPS` | 1,048,576 | Groups past which the grouping columns the rows imply are left out `Engine::implied` | yes | yes |
| **`crates/engine/src/preview_eval_percell.rs`** | | | | |
| `percell::MAX_CELLS` | 16,384 | Most cells whose members are folded without holding the groups | no | yes |
| `percell::FEW_PAIRS` | 262,144 | Pairs of a cell and a member up to which a scan has a place for each, whatever the rows | yes | yes |
| `percell::ROWS_PER_PAIR` | 4 | Rows for each such place above it | yes | yes |
| `percell::TASK` | 65,536 | Groups folded by a task (fixed | no | yes |
| `percell::MAX_KEPT_CELLS` | 4,096 |  | no | yes |
| **`crates/engine/src/preview_eval_percell_fold.rs`** | | | | |
| `percell::fold::FOLDED_CELLS` | 1,024 | Most cells that each task of a scan folds its groups into | no | yes |
| **`crates/engine/src/preview_eval_pred.rs`** | | | | |
| `pred::FEW_WANTED` | 8 | Constants compared with each value of a column one after the other | yes | yes |
| `pred::MIN_GROUPS` | 64 | The same over the rows of a grouping by several columns | yes | yes |
| `pred::PICK_CHUNK` | 32,768 | Values per task of `picks` | no | yes |
| `pred::ALLOWED_CODES` | 65,536 | Codes of a task of `allowed` | yes | yes |
| **`crates/engine/src/preview_eval_rowmeasure.rs`** | | | | |
| `rowmeasure::CHUNK` | 65,536 | Rows hashed by a task | no | yes |
| `rowmeasure::PARTS` | 256 | Parts the hashes of the rows are sorted by | yes | yes |
| **`crates/engine/src/preview_eval_storage.rs`** | | | | |
| `storage::FEW_FILTERS` | 2 | The same where that scan has few groups beside the rows `ROWS_PER_CODE` | yes | yes |
| `storage::MAX_FOLD` | 16,384 | Groups one aggregation folds together whatever the rows `most_folded` | no | yes |
| `storage::ROWS_PER_CODE` | 8 | Rows of the scanned table per code of a set, or per group folded, that make a grouped scan and its folds cost less than one more scan of the rows | yes | yes |
| `storage::ROWS_PER_LOOKUP` | 64 | Rows a scan reads while one group is found among numbered ones `numbered` | yes | yes |
| `storage::SLICED` | 4 | Values of a column for each one a slicer keeps, and rows of the table scanned, from which its first choice is a filter of the scan… | yes | yes |
| `storage::SLICED_ROWS` | 262,144 |  | yes | yes |
| `storage::BY_VALUE_FROM` | 131,072 | Data ids from which a column of numbers is held one a row for its sums `Engine::held_by_value` | yes | yes |
| `storage::BY_VALUE_ROWS` | 32 | Most rows for each id for that | yes | yes |
| `storage::BY_VALUE_PLAIN` | 65,536 | Rows from which a column whose codes are not compressed (a table of at most a million rows) has them so, however few its numbers | yes | yes |
| `storage::SHARED_ROWS_MIN` | 65,536 | Fewest rows of a table whose rows kept by filters are shared | yes | yes |
| `storage::FEW_KNOWN` | 8 | Rows of the table for each row kept from which the rows kept are read alone `Engine::few_rows_known` | yes | yes |
| `storage::MAX_ASKED` | 64 | Filters remembered as asked for once | yes | yes |
| `storage::FEW_HELD` | 3 | Rows of the table for each row kept from which the columns read there are held | yes | yes |
| `storage::HELD_FROM` | 1 | Times known rows are read before the columns read there are held | yes | yes |
| `storage::GROUPS_PER_ROW_LEFT` | 8 | Groups a scan could have, for each row its filters leave, from which only the combinations those rows hold are given one | yes | yes |
| `storage::MET_ROWS` | 65,536 | Rows from which the codes they hold are found by a scan | yes | yes |
| **`crates/engine/src/preview_eval_vectors.rs`** | | | | |
| `vectors::LEAST` | 16,384 | Fewest rows of a task | no | yes |
| `vectors::COST` | 16 | Rows of the cheapest scan that cost as much as one here `scan::threads_for` counts those) | yes | yes |
| `vectors::SPARSE` | 4 | A block whose rows kept are fewer than one in this many reads only them | yes | yes |
| `vectors::NEAR_VALUES` | 4,096 | Values of a column that are near when they are read by code | yes | yes |
| **`crates/engine/src/preview_store.rs`** | | | | |
| `store::KEPT_ROWS` | 1,048,576 | Rows of a table whose codes are unpacked to be read again | yes | yes |
| `store::SEGMENT` | 1,048,576 | Rows of a segment of a loaded column | yes | yes |
| **`crates/engine/src/preview_store_cut.rs`** | | | | |
| `store::cut::LEAST` | 131,072 | Fewest values of a column that is cut | yes | yes |
| `store::cut::SAMPLE` | 8,192 | Values looked at to tell whether a column has parts | yes | at night |
| `store::cut::MOST` | 65,534 | Most different values of a piece of a text, and most parts between marks | yes | yes |
| `store::cut::FEW` | 4,096 |  | yes | yes |
| `store::cut::APART` | 1 | Texts of a hundred that may not follow the others | yes | yes |
| `store::cut::SHAPES` | 4,096 | Different lengths of the parts together that are held | yes | yes |
| **`crates/engine/src/preview_store_fewrows.rs`** | | | | |
| `store::fewrows::FEW_ROWS` | 1,024 | Rows read alone, most | no | yes |
| **`crates/engine/src/preview_store_sought.rs`** | | | | |
| `store::sought::FROM` | 262,144 | Values of a column from which its texts are looked through | yes | yes |
| `store::sought::SHARE` | 16,384 | Texts a thread looks through at a time | yes | yes |
| **`crates/engine/src/preview_store_values.rs`** | | | | |
| `store::values::READ_AGAIN` | 2 | Texts decoded from a column's file, as many times over as it has values, past which they are written out `Values::keep_read_again` | no | yes |
| `store::values::COUNTED` | 64 | One text decoded in as many is counted, for all of them | yes | yes |
| `store::values::SOME_FROM` | 4,194,304 | Bytes of a dictionary from which a few values are read without the rest `Values::ready_for`, how many they are at most, and how many times | no | yes |
| **`crates/scan/src/between.rs`** | | | | |
| `scan::between::ROWS` | 1,048,576 | Rows a sum of ids or numbers takes before it is emptied | no | no |
| **`crates/scan/src/combined.rs`** | | | | |
| `scan::combined::PLACES_PER_ROW` | 8 | Combinations the columns could make, for each row kept, up to which a bit for each tells those the rows meet `Combined::met`, and most of them | yes | yes |
| `scan::combined::NEAR_PER_ROW` | 128 | The same where a core's own cache holds the bits: a filter that leaves few rows | yes | yes |
| `scan::combined::OWN_PLACES` | 4,096 | Places of a column from which it is read by its ids | no | yes |
| **`crates/scan/src/counts.rs`** | | | | |
| `scan::counts::TABLE_PLACES` | 4 | Places of a part per row it holds up to which they are counted in a table, not sorted | yes | yes |
| **`crates/scan/src/distinct.rs`** | | | | |
| `scan::distinct::PARTS` | 256 | Parts the rows are written to | yes | yes |
| `scan::distinct::LISTED_ROWS` | 2^25 | Rows whose groups and codes `distinct_lists` holds at once | no | plain loops |
| `scan::distinct::CLOSE` | 256 | Places of a part for each of its rows up to which they are marked in a bitmap of the part, not sorted | yes | plain loops |
| `scan::distinct::PART_BITS` | 21 | Bits of a part of the bitmaps | yes | yes |
| `scan::distinct::OWN_BYTES` | 5,242,880 | Most bytes of bitmaps each worker holds of its own, whatever the rows | no | yes |
| `scan::distinct::SHARES` | 2 | Shares of the rows for each worker where these follow the order of the groups `marked_apart` | yes | yes |
| `scan::distinct::TRIED_BLOCKS` | 8 | Blocks of a share read first, to tell whether it meets few groups | yes | yes |
| `scan::distinct::MARKED_ROWS` | 8,388,608 | Rows whose bits are written to the parts before those are marked | no | yes |
| `scan::distinct::ONE_BY_ONE` | 4 | Groups of a `Distinct` counted one by one before all of them are | yes | yes |
| `scan::distinct::TASK_WORDS` | 8,192 | Words of bitmaps one task reads at least | no | yes |
| **`crates/scan/src/exact.rs`** | | | | |
| `scan::exact::CELL_ROWS` | 2,097,152 | Rows whose parts a cell of `CellSums` takes before they are emptied | no | yes |
| `scan::exact::FEW_CELLS` | 256 | Cells of `CellSums` that take their rows in `TURNS` places in turn | yes | yes |
| **`crates/scan/src/firstmet.rs`** | | | | |
| `scan::firstmet::SHARE` | 65,536 | Rows a thread deals at once, and rows of a range, about | own tests | at night |
| `scan::firstmet::RANGE` | 16,384 |  | own tests | at night |
| `scan::firstmet::SPREAD` | 8,388,608 | The largest id from which it is worth it | own tests | at night |
| `scan::firstmet::PUT_OFF` | 262,144 | The largest id from which a column is numbered once a code is asked for `Numbering` | own tests | yes |
| `scan::firstmet::SAMPLED` | 16 | Blocks looked at to tell whether the ids are many, and rows for each id under which they are | yes | at night |
| `scan::firstmet::REPEATED` | 16 |  | yes | at night |
| **`crates/scan/src/firsts.rs`** | | | | |
| `scan::firsts::PART_ROWS` | 16,384 | Rows a part has, about, whose groups are told apart together | own tests | yes |
| `scan::firsts::MOST_PARTS` | 1,024 | Most parts | no | yes |
| `scan::firsts::ROWS_TO_ORDER` | 16 | Codes put in order for each row kept, at most, to tell ties apart | own tests | yes |
| `scan::firsts::CUT_AT` | 4,096 | Groups kept from which those of several parts are looked at together | own tests | yes |
| **`crates/scan/src/grouped.rs`** | | | | |
| `scan::grouped::PARTS` | 256 | Parts the rows are written to | yes | yes |
| `scan::grouped::SAMPLED_FROM` | 4,096 | Numbers of a group from which a sample says where to look | no | yes |
| `scan::grouped::SAMPLE` | 1,024 | Numbers of a sample, and how many of them are left on each side of the one looked for | no | yes |
| `scan::grouped::MARGIN` | 80 |  | yes | at night |
| **`crates/scan/src/idset.rs`** | | | | |
| `scan::idset::NEAR_BITS` | 8,388,608 | Bits a set always takes, met or not (1 MB) | no | at night |
| `scan::idset::FAR` | 16 | Bits for each row from which the ids are hashed | yes | at night |
| **`crates/scan/src/idtable.rs`** | | | | |
| `scan::idtable::NEAR_IDS` | 1,048,576 | Ids a table always has an entry for each of, held or not | no | yes |
| `scan::idtable::FAR` | 16 | Ids for each one held from which they are far apart | yes | yes |
| `scan::idtable::MANY` | 1,048,576 | Ids from which every thread writes the table | own tests | yes |
| `scan::idtable::SHARE` | 65,536 | Ids a thread writes at once | own tests | yes |
| `scan::idtable::FEW` | 8 | Ids of a bucket looked at one after the other | yes | yes |
| `scan::idtable::NEAR_CODES` | 4,096 | Entries of a table that stays in the nearest cache | own tests | yes |
| **`crates/scan/src/keep.rs`** | | | | |
| `scan::keep::GATHERED` | 131,072 | Rows a task reads for the codes of those kept `RowSet::codes_of` | no | yes |
| `scan::keep::COUNTED_WORDS` | 65,536 | Words of rows a task counts the bits of | no | yes |
| `scan::keep::CODE_ROWS` | 1,048,576 | Rows of one segment made of codes `RowSet::segments_of_codes` | no | yes |
| `scan::keep::MIN_RUN` | 4 | Fewest rows a run holds on average for its segment to stay run-length encoded | yes | at night |
| `scan::keep::SHARE` | 16,384 |  | no | yes |
| **`crates/scan/src/lib.rs`** | | | | |
| `scan::MORSEL` | MORSEL_ROWS | `MORSEL_ROWS`, which the tests draw | no | yes |
| `scan::ROWS_PER_THREAD` | ROWS_PER_THREAD | The two, where the tests draw them | no | yes |
| `scan::PARALLEL_MIN_ROWS` | PARALLEL_MIN_ROWS |  | no | yes |
| `scan::CHEAP_ROWS_PER_THREAD` | 262,144 | Rows per worker of the cheapest loops (`mask`, `rows` | no | yes |
| `scan::SINK_BUDGET` | 2^30 | Most bytes of sink state all the workers of one scan may hold together | no | yes |
| `scan::SINK_BYTES_PER_ROW` | 8 | Bytes of a worker's sink that take as long to clear and merge as a row to read | yes | yes |
| `scan::FEW` | 4 | A filter that allows fewer than one id in twice this many of the grouping's own column is not left to the grouping `Plan::fold_pred` | yes | yes |
| `scan::MOST` | 10 | A block where a filter drops fewer than one row in this many has its rows tested one by one | yes | yes |
| `scan::SPARSE` | 16 | A block with at most one row in this many kept has them listed bit by bit | yes | yes |
| `scan::MANY_CODES` | 65,536 | Fewest values of a column for a few of them to be looked for one by one | own tests | yes |
| `scan::FEW_CODES` | 16 | Most codes looked for so | yes | yes |
| `scan::FEW_LOOKED_FOR` | 4 | Most ids looked for in the packed words one after the other | yes | yes |
| `scan::PIECE` | 262,144 |  | no | yes |
| `scan::SAMPLED_FROM` | 1,048,576 | Fewest rows of a table whose filters are ordered by what they keep of some of its rows | own tests | yes |
| `scan::READ_BY` | 16,384 | Rows of the parts `Selection::rows_read` looks at | no | no |
| `scan::MARKED` | 4 | Where one row in so many of a block is kept, or more, rows are counted without a list of those kept | yes | yes |
| `scan::RANGED_MIN_BYTES` | 8,388,608 | Sinks of more groups than this (per worker) are radix-partitioned by group | no | yes |
| `scan::PARTITION_BYTES` | 262,144 | State of one partition of a radix-partitioned scan | no | yes |
| `scan::PARTITIONS` | 2,048 | Most partitions of a radix-partitioned scan, about | no | yes |
| `scan::ROUTED_DEFAULT_BYTES` | 2^27 | Most bytes of routed rows a radix-partitioned scan holds at once whatever its cap | no | yes |
| `scan::BITMAP_UNION` | 128 | `SparseDistinct::count_union` marks a bitmap from one code per this many of the column's | yes | yes |
| **`crates/scan/src/members.rs`** | | | | |
| `scan::members::PART_ROWS` | 8,192 | Rows of a part, about | no | yes |
| `scan::members::STEP` | 4,096 | Rows added between two looks at the room of a table | no | yes |
| **`crates/scan/src/membersets.rs`** | | | | |
| `scan::membersets::STRETCH` | 512 | Words of a stretch of members | no | yes |
| `scan::membersets::A_MEMBER` | 16 | Words gone through in the time one member of a list is judged, about | yes | at night |
| **`crates/scan/src/onepass.rs`** | | | | |
| `scan::onepass::FEW` | 256 | Cells up to so many take their rows in `TURNS` places in turn | yes | yes |
| `scan::onepass::RARE` | 3 | Where fewer than so many rows in four of a block are kept, the others are left before a cell or a number is looked up for them | yes | yes |
| `scan::onepass::ALONE` | 8 | Where fewer than one row in so many is kept, the kept ones alone are unpacked | yes | yes |
| **`crates/scan/src/ordered.rs`** | | | | |
| `scan::ordered::RANGE_GROUPS` | 4,096 | Fewest groups of a range | no | no |
| `scan::ordered::MAX_RANGES` | 1,024 | Most ranges the rows are routed to | no | no |
| **`crates/scan/src/packed.rs`** | | | | |
| `scan::packed::ALONE` | 12 | Rows of a block are read alone, each out of its word, where they are at most one in this many | yes | yes |
| `scan::packed::RUNS` | 4,096 | Runs of a piece of a segment `Packed::pieces` | no | plain loops |
| `scan::packed::COUNT_COPIES` | 1,024 | Most places whose rows are counted in four copies `Counted` | no | yes |
| **`crates/scan/src/placed.rs`** | | | | |
| `scan::placed::RANGE` | 8,192 | Rows of a range, about | no | yes |
| `scan::placed::RANGES` | 1,024 | Most ranges | no | yes |
| `scan::placed::SAMPLE` | 8,192 | Keys looked at to know how they are spread | no | yes |
| `scan::placed::SHARE` | 16,384 | Rows dealt out by a task, fewest | no | yes |
| `scan::placed::LARGE` | 131,072 | Rows of a range that every thread counts together | no | yes |
| `scan::placed::FEW` | 24 | Rows put in order by comparing them | yes | yes |
| `scan::placed::HEAP` | 48 | Rows of one digit past which the next ones tell them apart `Room::settle` | yes | yes |
| `scan::placed::KEYS_PER_ROW` | 3 | Keys there may be, for each row of a range, for its rows to be counted by key rather than put in order | yes | yes |
| **`crates/scan/src/pool.rs`** | | | | |
| `scan::pool::TABLE_PART` | 16,384 | Entries of a `table` one task makes | no | yes |
| `scan::pool::FOLDED` | 32,768 | Slots folded one after the other below which it takes less than waking a worker | no | yes |
| `scan::pool::PART` | 4,096 | Slots of a part of `parts` | no | yes |
| `scan::pool::JOINED` | 32,768 | Elements joined below which one thread does it | no | yes |
| `scan::pool::ROWS` | 4,096 | Rows of a part of `fill_rows` | no | yes |
| `scan::pool::SORTED` | 16,384 | Elements sorted by one task | no | yes |
| **`crates/scan/src/reals.rs`** | | | | |
| `scan::reals::SHARE` | 16,384 | Values whose grid a task finds | no | yes |
| `scan::reals::READ_SHARE` | 65,536 | Rows of a column of doubles that a task puts in their places as an import kept them | no | yes |
| `scan::reals::ROW_SHARE` | 65,536 | The same by their codes | no | yes |
| `scan::reals::LISTED` | 3 | The part of a block a filter has to leave at most for its rows to be listed and read alone | yes | yes |
| `scan::reals::COUNTED` | 262,144 | Places of a table of the rows of each value in every group up to which the rows are counted first | no | yes |
| `scan::reals::ROWS_A_PLACE` | 6 | Rows for each of those places on each thread, which are read once more at the end (1 M rows of 9,000 values | yes | yes |
| `scan::reals::ROWS_A_VALUE` | 64 | Rows for each value of a column added in one group, whose blocks cost less | yes | yes |
| `scan::reals::FEW_GROUPS` | 256 | Groups up to which each takes its rows in `TURNS` places in turn | yes | yes |
| **`crates/scan/src/routed.rs`** | | | | |
| `scan::routed::MOST_PARTS` | 512 | Most parts | no | plain loops |
| **`crates/scan/src/sums.rs`** | | | | |
| `scan::sums::BY_ID_MAX` | 4,096 | Most data ids of a lone grouping column whose words are numbered by its ids | no | yes |
| `scan::sums::EVERY_GROUP_BYTES` | 524,288 | Most bytes of words a worker holds for every group | no | yes |
| `scan::sums::PARTITION_BITS` | 14 | Groups of a range, as a power of two | yes | yes |
| `scan::sums::PARTITION_BITS_LEAST` | 12 | Fewest groups of a range, as a power of two, where larger ones would be too few for the workers | yes | yes |
| `scan::sums::PARTITIONS_EACH` | 4 | Ranges for each worker, at least, for two of them to want the same one seldom | yes | yes |
| `scan::sums::PARTITIONS_NEAR` | 64 | Most ranges made for that | yes | yes |
| `scan::sums::PARTITIONS` | 128 | Most ranges of groups, while they hold few enough groups | yes | yes |
| `scan::sums::PARTITION_ROWS` | 4,096 | Rows of a range a worker sorts out before it adds them, at least on average | no | yes |
| `scan::sums::CHUNK_MAX` | 16 | Most morsels a worker sorts at once | yes | yes |
| `scan::sums::SORTED_BYTES` | 2^27 | Most bytes of sorted rows the workers hold together, whatever the memory they may use | no | yes |
| `scan::sums::FEW_RUNS` | 8 | Runs of groups in a block of which some rows are dropped, at most, for the others not to be listed | yes | plain loops |
| `scan::sums::ENDS_PART` | 32,768 | Values whose smallest and largest one task finds | no | yes |
| `scan::sums::NARROW_ROWS` | 128 | Fewest rows added up in 32 bits at a time for that to be worth it | yes | yes |
| **`crates/scan/src/tells.rs`** | | | | |
| `scan::tells::TASK` | 65,536 | Rows of a task, and those of a block read at once | own tests | yes |
| **`crates/scan/src/tuples.rs`** | | | | |
| `scan::tuples::PART_ROWS` | 8,192 | Rows of a part, about | no | yes |
| `scan::tuples::OWN_COUNTS` | 4,096 | Groups up to which each task of `combination_counts` has counts of its own | no | yes |
| **`crates/scan/src/wide.rs`** | | | | |
| `scan::wide::BITS` | the widest |  | no | yes |
| **`crates/vertipaq/src/coded.rs`** | | | | |
| `vertipaq::coded::LARGE` | 65,536 | The slots from which an index takes more room than the processor's own caches | own tests | yes |
| `vertipaq::coded::ROWS` | 65,536 | The rows of a column put after another at once `CodedColumn::append_numbers` | own tests | no |
| `vertipaq::coded::FEW` | 5 | The distinct values, the blank included, that are compared one after the other instead of looked up | yes | yes |
| **`crates/vertipaq/src/codes.rs`** | | | | |
| `vertipaq::codes::FLAT` | 65,536 | The greatest code from which codes made together are held as they are | own tests | yes |
| `vertipaq::codes::FLAT_ROWS` | 1,048,576 | The rows past which what loads a column packs its codes anyway | no | yes |
| `vertipaq::codes::LOOSE_ROWS` | 2^25 | The rows of a column whose codes are held as they are until something else packs them | no | yes |
| `vertipaq::codes::TASK` | 8 | The blocks a thread packs at once | yes | yes |
| **`crates/vertipaq/src/distinct.rs`** | | | | |
| `vertipaq::distinct::MANY` | 65,536 | The distinct values from which numbers are held as numbers (few in tests) | own tests | yes |
| **`crates/vertipaq/src/firsts.rs`** | | | | |
| `vertipaq::firsts::SMALL` | 262,144 | The slots of the table of hashes, which stays in the processor's caches, and those looked at for a number before the table is known to be too small | own tests | yes |
| `vertipaq::firsts::NEAR` | 64 |  | yes | yes |
| `vertipaq::firsts::SAMPLE` | 32,768 | The rows looked at to tell whether they have few numbers | own tests | yes |
| `vertipaq::firsts::SPARSE_PLACES` | 1,048,576 | The fewest places from which those that some row has are numbered first | own tests | yes |
| **`crates/vertipaq/src/growing.rs`** | | | | |
| `vertipaq::growing::MANY` | 131,072 | The distinct values from which the rows that follow wait (few in tests) | own tests | yes |
| `vertipaq::growing::MANY_APART` | 16,384 | The texts of some rows from which they wait whatever the column holds, most having one of their own | own tests | yes |
| `vertipaq::growing::BLOCK` | 65,536 | The rows a thread takes at once | own tests | yes |
| `vertipaq::growing::PART` | 16,384 | The values of a part, about | own tests | yes |
| `vertipaq::growing::MADE` | 1,048,576 | The texts made before they are put in the column | own tests | yes |
| `vertipaq::growing::AGAIN_AT_ONCE` | 16 | The rows kept for later whose codes are made at once | yes | yes |
| `vertipaq::growing::SHORT` | 32,768 | The rows under which a chunk is short | own tests | yes |
| `vertipaq::growing::GATHERED` | 65,536 | The rows gathered | own tests | yes |
| **`crates/vertipaq/src/later.rs`** | | | | |
| `vertipaq::later::PLACES_EACH` | 16 |  | yes | yes |
| `vertipaq::later::PLACES_LONG` | 4 |  | yes | yes |
| `vertipaq::later::FEW_PLACES` | 65,536 | The least of them there may be | own tests | yes |
| **`crates/vertipaq/src/numpool.rs`** | | | | |
| `vertipaq::numpool::BLOCK` | 65,536 | Numbers written out by a thread at once | own tests | yes |
| **`crates/vertipaq/src/textpool.rs`** | | | | |
| `vertipaq::textpool::STEP` | 1,024 | The places a step of `TextPool::near` stands for (few in tests) | own tests | yes |
| `vertipaq::textpool::BLOCK` | 65,536 | Texts copied, written out or shared out by a thread at once | own tests | yes |
| `vertipaq::textpool::HOLES` | 64 | Repeated texts among those of a buffer, one in so many, from which the others are copied out of it | yes | yes |
| `vertipaq::textpool::SHARE` | 16,384 | The texts of a share looked at together `all_apart` | own tests | yes |
| `vertipaq::textpool::SHARES` | 16 | The shares a thread looks at one after the other | yes | yes |
| **`crates/vertipaq/src/texts.rs`** | | | | |
| `vertipaq::texts::COUNTED` | 4,096 | Rows after which the distinct texts met are first counted (few in tests) | own tests | yes |
| `vertipaq::texts::SOME` | 4,096 | Texts looked at to tell whether half of them come again `TextRows::shared` | own tests | no |

## Met by no question

Eight (2027-01-01), after `the_cuts_of_columns_of_many_values_change_no_answer` was written for the twenty-five there were. None is known to hide a fault.

- `scan::ordered::RANGE_GROUPS` and `MAX_RANGES`: no question of the engine asks that kernel any more; its own tests compare it with a plain loop.
- `vertipaq::coded::ROWS` and `vertipaq::texts::SOME`: rows put after others as they are loaded, not as they are asked; the tests of `bicraft-vertipaq` have both at a size that a few rows cross.
- `scan::READ_BY`: an estimate that chooses a way, read where one of two thousand products and more is asked (`BICRAFT_FUZZ_MEMBERS=3000`).
- `batch::standing::SAMPLE`, `fewrows::SHARED`, `scan::between::ROWS`: a place among many numbers that no other way finds, the codes of a few rows shared out, and a sum emptied every million rows. Their neighbours in the same functions are crossed.

## Not drawn

- **Sizes of arrays**, known when the program is built: `BLOCK` of `crates/scan` (2,048 rows, crossed by the models of 2,047 to 7,050 rows), `STEP`, `LANES`, `TURNS`, `TABLE_SMALL` to `TABLE_LARGEST`, `COPIES`, `FAR_BITS`, the `BLOCK` of the plan's
  expressions (8 in the tests of the engine) and the `TASK` of its texts (16), `BLOCK` of `crates/vertipaq/src/codes.rs`.
- **Limits past which a question is refused**: `MAX_PAIRS`, `MAX_DEPTH`, the caps of memory; `MOST_READ` and `REFERRED` are lowered by name alone, for the words of the refusal (`limits_tests`). A smaller one gives another answer, which is right.
- **What a file holds**: the sizes of `store_part.rs`, `rowids.rs`, `stored.rs`, and of the encoder.
- **What goes with the evaluator** when it does: the bounds of `preview_eval_leading.rs`, `_fan.rs`, `_iterx.rs`, `_found.rs`, `_numbered.rs` and their like, small in every test of the engine already.
