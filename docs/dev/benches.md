# The benches

How BIcraft's speed and memory are measured, for those who work on the code. What a user waits for is in
[benchmarks.md](../benchmarks.md); every measure taken from October to December 2026, with what was changed after it,
is in [the log](../history/benchmarks-log.md).

| Command | What it measures |
|---|---|
| `cargo xtask bench everyday` | what a user does, on reports of several sizes: the figures of the user's page |
| `cargo xtask bench` | the readers, writers and codecs called directly, then the command line and MCP |
| `cargo xtask bench recent` | the Navigator, refresh by source, the Power Query editor, DirectQuery, exports, the app's start |
| `cargo xtask engine-bench` | DAX questions on a sales star, 10,000 to 100 million rows, answers checked |
| `cargo xtask engine-bench unseen` | the same kinds of questions on models drawn from a seed |
| `cargo xtask csv-bench` | a CSV file into columns |
| `cargo xtask small-machine` | commands on large files with little memory and few cores |
| `cargo xtask concurrency-bench`, `load`, `readers` | a server under several readers ([web-deployment.md](web-deployment.md)) |
| `cargo xtask ui-speed`, `visuals-speed` | the window ([ui-perf.md](../history/ui-perf.md)), the drawing of each visual ([visuals-speed.md](visuals-speed.md)) |

All of them make their own data. Each command without a step, or with a wrong one, prints its options.

## Before you believe a figure

- **An idle machine.** No build, no test, no other program at work. `bench everyday` and `bench recent` wait for one
  and mark what they measured without it `BUSY MACHINE`; the others do not look.
- **A release build.** The benches build it themselves; a debug `xtask` starts itself again in release.
- **Compare within one run**, or two builds taking turns: the speed of a virtual machine or of a laptop changes over
  the day. Before drawing a conclusion from one number, run the case again with `--filter`.
- **Right answers first.** A gain on a wrong answer is no gain: the engine's benches compare the answers.
- **A figure keeps its version, its machine and its date**, or it is not written down.

## What a user does

```text
cargo xtask bench everyday [--rows 100000,1000000,10000000] [--runs 5] [--dir DIR] [--json PATH]
                           [--quiet-wait MINUTES]
```

`xtask/src/bench/everyday.rs`. For each size, a report is made from CSV files, then opened, read, changed, saved and
refreshed, each part in a fresh process with an empty home folder, `--runs` times. The engine and the renderer are called
as the app's window calls them: only the page shown is computed, and an act that shows a page ends when that page is
drawn. A visual without its figures fails the bench. On Linux the report's file is taken out of the system's memory before
it is opened; elsewhere it is not, and opening says less. The start of the window and the time of the screen are left out.

At a version that changes the engine, loading or saving, the command is run twice and
[benchmarks.md](../benchmarks.md) is written again from it.

## The parts called directly

```text
cargo xtask bench [--quick] [--real] [--real-file PATH] [--filter TEXT] [--json PATH]
                  [--no-build] [--cli-only] [--keep]
```

| Option | Effect |
|---|---|
| `--quick` | Smaller sizes and a quarter of the runs; without the largest cases. |
| `--real` | Adds the local sample `$BICRAFT_TESTDATA/sample1/report.pbix`; `--real-file` names another file. Only times and counts are printed. |
| `--filter TEXT` | Only the cases whose group or name contains `TEXT`, in either case. |
| `--json PATH` | Also writes the median, the 95th percentile, the fastest run, items and bytes. |
| `--no-build` | Takes `target/release/bicraft-cli` as it is; without it the bench builds it first. |
| `--cli-only` | Only the cases that start `bicraft-cli`. |
| `--keep` | Keeps the generated files, to profile a case by hand. |

The harness is `xtask/src/bench.rs`, the cases `xtask/src/bench/inproc.rs`, the generators `bench/synth.rs` and
`bench/vertipaq.rs`. The cases that call the crates need the `bench` feature, which `cargo xtask bench` turns on by
starting itself again, so that the other `xtask` commands do not build the whole workspace. On Linux they run with the
allocator of the released programs: figures taken before 2026-12-31, with the system's, do not compare with later ones. A case runs once untimed,
then up to its number of runs within 20 seconds (4 with `--quick`); what it changes is made anew outside the timed part.

## Recent features

`cargo xtask bench recent gen --rows N --out DIR` writes the files, and the statements that load them in PostgreSQL,
MySQL and SQL Server (`postgres.sql`, `mysql.sql`, `sqlserver.sql`); `bench recent run --data DIR` runs each case in a process of its own (`--pg`, `--mysql`,
`--sqlserver` for the databases, `--app` for the folder of the release programs, `--list` for the names). A case fails when its timed runs skipped the work of the
first. [Method and figures](../history/benchmarks-log.md#recent-features-2026-12-02).

The cases `dq.SOURCE.PATH` read a table visual live, from `pg`, `mysql` or `sqlserver`: a sum (`grouped`), a sum of products (`sumx`), one that reads the other table (`related`) or some rows (`filter`), which the
source adds up, and one that reads the rows (`rows`). The licence of SQL Server forbids publishing its times: they stay on the machine that measured them.

## CSV ingestion

`cargo xtask csv-bench --csv FILE`, on the `Ventes.csv` of `engine-bench gen`: time, peak memory and a checksum of the
rows, to compare two builds.

## The DAX engine bench

`engine-bench gen` makes the star and the commands that build its `.pbix`, `bicraft` and `rounds` ask the 22 questions of
`xtask/engine-bench/queries.json` through `bicraft-cli mcp`, `compare` and `check` compare the answers with the reference.
*Cold* is with the kept answers forgotten before each run, *warm* with them, *start* in a fresh process.
[Model, questions, data and harness](../history/benchmarks-log.md#the-dax-engine-bench).

### Big dimension and skewed data

`gen --variant bigdim` adds a table of millions of customers, `--variant skew` keys of which a few hold most rows
([figures](../history/benchmarks-log.md#big-dimension-and-skewed-data-2026-10-26)).

### Data nobody tuned for

`engine-bench unseen models|gen|run|report|answers`: seventeen kinds of models whose names, sizes, values and order a
seed draws, and questions of the kinds a visual asks, some put together at random. A change made for speed is measured
here on a seed nobody looked at before. [The models and the questions](../history/benchmarks-log.md#data-nobody-tuned-for-2026-12-23).

## Large files on a small machine

`cargo xtask small-machine gen`, then `run --bin EXE --dir DIR --memory 1G,2G,none --cores 2`, on Linux as root: each
command in a memory cgroup of its own, its time, its peak, and whether it ended well, was refused or killed. `--only column,table`: a calculated column, a calculated table of every row.
[Figures](../history/benchmarks-log.md#large-files-on-a-small-machine-2026-12-24).

## One subject at a time

Smaller programs time one mechanism: the examples of `crates/engine/examples/` (`many_pages`, `wide_bench`, `deep_bench`,
`refresh_bench`…) and of `crates/data/examples/` (`load_bench`, `m_stream_bench`…). Each says at its top how it is run.
