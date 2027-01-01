# How fast is a report? BIcraft beside DuckDB, Polars and DataFusion

Measured on 2026-12-30 with BIcraft 0.16.1, DuckDB 2.0.1, Polars 2.2.0 and DataFusion 56.0.0, the newest releases that day.

## In short

A report is a page of charts, tables and figures. Somebody opens it, looks, clicks a filter, and once in a while loads its data again. Behind each chart there is a sum to do over the
rows, and this page says how long four free programs take for those sums.

- **Clicking a filter**: once a report is in use, BIcraft is first on all three. Over 45 million rows it has the new figures in 0.10 seconds, the three others in 0.20 to 0.59. The very first click is another matter: over the satellites' photographs DuckDB is ahead.
- **Opening**: over the two large reports BIcraft is first; over the small one it is not, by 0.02 seconds.
- **Loading the data again**: BIcraft is first on the three reports.
- **BIcraft is slower** for the first clicks after some loads, to open a file for one single figure, to find one order by its number, to load some data, and for some groups that the table does not hold; one of its files is the largest of all. [Its losses](#where-bicraft-is-slower) are below, and every one of them is in the [tables](results/tables.md).

**Is it fair to compare them?** Only in part. BIcraft opens and edits Power BI reports. The three others have no report, no chart and no click: they are calculating parts that programmers
put inside their own software. What all four can do is the calculation behind a page, so that is all we time. Nobody draws anything here. If you want to open a report, the three others will
not do it. If you write a program of your own, BIcraft is probably not what you need.

## Three reports, used

Each report is one page of eight visuals (large single figures called cards, lines, bars, a cross-table with its totals, a top 10 or 20, a list of 100 rows) and one slicer, the list on the page where one picks a month or a country, over real public data:

| Report | Rows | Its slicer |
|---|---:|---|
| Flights that left New York in 2013 | 0.3 million | the month |
| Photographs of the Earth by the Landsat satellites, 1972 to 2021 | 9.6 million | the year |
| Readings of the world's weather stations, 1948 and 1949 | 45 million | the country |

All times are in seconds, from the action until the figures of all eight visuals are ready; less is better, and the best is in bold. **Under a tenth of a second, a person hardly sees a wait**: over the
flights no engine takes more than 0.13 seconds for anything, and who is first matters little.

**You open the report.** Its file is on the disk, and the computer has not read it yet.

| | BIcraft | DuckDB | Polars | DataFusion |
|---|---:|---:|---:|---:|
| Flights | 0.063 | 0.047 | **0.046** | 0.105 |
| Satellites | **0.36** | 0.44 | 0.58 | 1.04 |
| Weather | **0.55** | 1.35 | 1.39 | 3.09 |

**You click the slicer for the first time**, just after opening.

| | BIcraft | DuckDB | Polars | DataFusion |
|---|---:|---:|---:|---:|
| Flights, "July" | **0.011** | 0.016 | 0.019 | 0.031 |
| Satellites, "2020" | 0.15 | **0.11** | 0.21 | 0.31 |
| Weather, "Canada" | **0.12** | 0.29 | 0.25 | 0.44 |

**You go on clicking.** Everything has been read by then; the middle one of three different clicks.

| | BIcraft | DuckDB | Polars | DataFusion |
|---|---:|---:|---:|---:|
| Flights | **0.007** | 0.018 | 0.013 | 0.020 |
| Satellites | **0.033** | 0.107 | 0.050 | 0.074 |
| Weather | **0.10** | 0.40 | 0.20 | 0.59 |

**You load the data again**, all columns of all tables from their files (Parquet, a common format for tables), and the page comes back.

| | BIcraft | DuckDB | Polars | DataFusion |
|---|---:|---:|---:|---:|
| Flights | **0.05** | 0.13 | 0.09 | 0.10 |
| Satellites | **1.00** | 2.20 | 1.38 | 1.55 |
| Weather | **0.68** | 3.39 | 2.19 | 2.85 |

**The computer's memory it takes**, at most, the data loaded and the slicer clicked, in GB.

| | BIcraft | DuckDB | Polars | DataFusion |
|---|---:|---:|---:|---:|
| Flights | **0.12** | 0.15 | 0.18 | 0.24 |
| Satellites | **2.63** | 4.52 | 3.59 | 4.15 |
| Weather | **0.84** | 3.23 | 5.81 | 5.40 |

Each figure is the middle one of five to ten tries, on 4 processor cores; the slowest and the fastest try, each click and the same on a single core are in [results/tables.md](results/tables.md).

## Where BIcraft is slower

- **The first clicks after loading the satellites' data again.** BIcraft takes 0.30, then 0.17, then 0.08 seconds; Polars 0.06, 0.05 and 0.05, DuckDB 0.11, 0.11 and 0.09. Just after opening the file, the first click takes it 0.15 where DuckDB takes 0.11. BIcraft prepares a column the first time somebody needs it, and the
  first clicks pay for that. After loading the weather again, the first click is behind Polars too (0.16 for 0.15).
- **The file on the disk.** The satellites' report is 1.55 GB for BIcraft, 0.83 GB for DuckDB, 1.09 GB in Parquet. (The weather's is the smallest of all: 0.09 GB for 0.35 and 0.16.)
- **Opening a file for one single figure.** Asked one question instead of a page, over [60 openings](results/tables.md), BIcraft takes 7.4 seconds in all, DuckDB 4.3, Polars 5.0, DataFusion 5.9; it is behind on 53 of the 60.
- **Finding one order or one customer by its number.** 34 such searches take BIcraft 0.82 seconds in all, Polars 0.34, DuckDB 0.38, DataFusion 0.75. At worst it takes 0.34 seconds where Polars takes 0.10.
- **Loading some data.** Of 20 sets of data BIcraft loads three more slowly than the fastest other, at worst in 0.57 seconds for 0.37 (Polars).
- **Grouping by something that the table does not hold**, [explained below](#questions-that-a-report-rarely-asks): at worst 0.47 seconds where DuckDB takes 0.14.

## One visual at a time

Three reports are few. So we also made seventeen other sets of data at random (sales, stocks, phone calls, sensors…, 10 million rows in the largest table of each), and asked what the visuals of a report ask,
one after the other. The last line is thirty questions on each of the three real sets above. Seconds, added up:

| In a report | Questions | BIcraft | DuckDB | Polars | DataFusion | BIcraft first, level, behind |
|---|---:|---:|---:|---:|---:|---:|
| cards | 25 | 0.02 | 1.07 | 1.34 | 1.41 | 25, 0, 0 |
| charts and tables by one to four columns | 176 | 2.45 | 9.16 | 11.0 | 25.0 | 163, 7, 6 |
| the same under slicers | 72 | 0.68 | 3.68 | 3.69 | 71.0 (2 at 30 s) | 69, 0, 3 |
| cross-tables with totals | 13 | 0.14 | 0.80 | 1.12 | 4.82 | 13, 0, 0 |
| last year, year to date, running totals | 52 | 0.40 | 0.94 | 1.55 | 1.43 | 52, 0, 0 |
| how many different customers, products…, in a chart | 20 | 0.37 | 2.26 | 3.35 | 3.49 | 20, 0, 0 |
| rankings and top 10 | 100 | 1.34 | 5.12 | 5.95 | 12.6 | 99, 1, 0 |
| shares, medians, averages of averages | 64 | 0.98 | 6.60 | 6.49 | 8.58 | 64, 0, 0 |
| search box | 35 | 0.52 | 2.07 | 2.12 | 2.32 | 35, 0, 0 |
| long tables, the first 500 rows | 34 | 0.86 | 7.98 | 10.7 | 19.9 | 34, 0, 0 |
| 30 to 90 calculated figures in one table | 17 | 1.95 | 8.32 | 7.03 | 194.3 (5 at 30 s) | 17, 0, 0 |
| one order or customer looked up by its number | 34 | 0.82 | 0.38 | 0.34 | 0.75 | 11, 2, 21 |
| lists of rows | 52 | 0.42 | 1.94 | 5.16 | 4.14 | 50, 0, 2 |
| the questions written for the three real sets | 90 | 1.33 | 9.35 | 4.73 | 8.86 | 83, 2, 5 |

*Level*, about as fast, is within a tenth of the fastest of the three others, whichever that is on that question.

DataFusion did not finish seven questions: five tables of 30 to 90 calculated figures were stopped at 30 seconds, the limit for everybody, and two charts under "this year *or* that place" ended the program (asked again alone, one of them was still running after 40 seconds and held [7 GB](results/checks.md)). Each counts 30 seconds.

**All of it together**, loading (20), these questions and the first 43 of the next part, 847 in all. The questions put together at random are not in it: they ran over 1 million rows, and have their own lines below.

| | BIcraft | DuckDB | Polars | DataFusion |
|---|---:|---:|---:|---:|
| Seconds | 21.5 | 83.3 | 78.2 | 371.1 |
| Without the seven questions above, for anybody | 20.8 | 80.1 | 75.1 | 161.1 |
| Another run: one core, the seventeen sets at 1 million rows (846 lines) | 15.3 | 76.1 | 56.1 | 95.3 |

On 4 cores BIcraft is first on 778 of the 847, level on 23, behind on 46; on one core, first on 756 of 846, level on 35, behind on 55. Such a total depends on what we chose to ask: the lines above say more.

## Questions that a report rarely asks

These are nearer to what somebody types into a database, so they stand apart. In a report, one groups by a column that is there: the month, the country. Here the group **is not in the data; the question makes it**. Take these orders:

| Order | Amount |
|---|---:|
| FR-1024 | 120 |
| FR-1031 | 80 |
| DE-0007 | 50 |

No column says the country. "The amount by the first two letters of the order" makes one while it answers: FR 200, DE 50. Somebody who makes a report would add a column "Country" once and for all, and the question would become an ordinary one.

| Seconds, added up | Questions | BIcraft | DuckDB | Polars | DataFusion | BIcraft first, level, behind |
|---|---:|---:|---:|---:|---:|---:|
| the group made from a text or a time: by its first letters, in capitals, by its hour… (10 million rows) | 43 | 1.90 | 2.59 | 2.61 | 3.52 | 34, 3, 6 |
| 340 questions put together at random by a program, so that nobody can prepare for them, 1 million rows: those that make their own column | 147 | 1.51 | 2.07 | 2.51 | 4.29 | 84, 13, 50 |
| the 193 others | 193 | 0.86 | 2.10 | 2.54 | 5.24 | 167, 14, 12 |

BIcraft is ahead in the sums, and behind on a third of the questions that make their own column.

## What changed since BIcraft 0.16.0

The two versions, taking turns on this machine over the same rows. This was a run of its own, with BIcraft alone in memory, so its figures for 0.16.1 are not quite those above: compare the two columns with each other only. Seconds, added up; what became slower first.

| | 0.16.0 | 0.16.1 |
|---|---:|---:|
| cards | 0.007 | 0.010 |
| one order or customer looked up by its number | 0.668 | 0.964 |
| a click on a slicer, asked again and again | 0.490 | 0.510 |
| the same under slicers | 0.543 | 0.554 |
| shares, medians, averages of averages | 0.795 | 0.810 |
| how many different customers, products…, in a chart | 0.338 | 0.344 |
| last year, year to date, running totals | 0.337 | 0.341 |
| rankings and top 10 | 1.160 | 1.166 |
| a click on a slicer, the first ones after opening | 0.650 | 0.652 |
| cross-tables with totals | 0.129 | 0.130 |
| charts and tables by one to four columns | 2.163 | 2.156 |
| long tables, the first 500 rows | 0.758 | 0.755 |
| 30 to 90 calculated figures in one table | 1.802 | 1.794 |
| lists of rows | 0.362 | 0.356 |
| a report's file opened from the disk, its page answered | 0.923 | 0.907 |
| the questions written for the three real sets | 1.394 | 1.316 |
| the first time each question is asked | 26.053 | 22.545 |
| a report's data loaded again, its page answered | 1.831 | 1.514 |
| loading, to the first answer | 8.293 | 6.756 |
| a group that the question makes from a text or a time | 2.631 | 1.610 |
| search box | 1.010 | 0.441 |

The first line is three thousandths of a second in all. The second has one cause: showing **all the rows** of one order takes 0.06 seconds where it could take 0.002. In 0.16.0 the first chart filtered on an order took a third of a second to
prepare the search, and the lists after it gained from that; 0.16.1 no longer makes that chart wait (0.05 seconds), and the lists do not gain. Whatever else is slower is so by less than a tenth, which is noise here. [All kinds of questions](results/since-0160.md).

## What each is made for

These totals say which is faster at *this* work, and no more.

- **DuckDB** is a whole SQL database in a library: transactions, a file format of its own, data larger than memory, many sources and extensions.
- **Polars** is a data frame library for Python, Rust and others. Its users mostly write expressions, not SQL; here it is asked through its SQL interface, and its
  expressions can say things that SQL cannot.
- **DataFusion** is a query engine that others build their own systems on, and it is made to be extended.
- **BIcraft** opens, edits and writes Power BI files and computes DAX. Its engine is made for the questions of a report over a model of related tables. It does not
  answer SQL, and it is no general database.

What should be known when reading the figures:

- **BIcraft's authors wrote this bench**, the reports and the questions. That is why the data were drawn at random after the program was built, why the three reports use data we did not make, and why everything needed to check it is here.
- **Each keeps the data in a form of its own**: BIcraft the distinct values and a code for each row, DuckDB compressed tables, Polars and DataFusion columns of Arrow with texts of few values coded. Making that form is in everybody's time.
- **32 of the 847** are answered by BIcraft from what loading had already counted, without reading a row: 0.03 seconds, where the others take 1.8 to 2.2. They are in the totals, since loading paid for them. Taking them out changes no order.
- **It all runs on a virtual machine** in a cloud, whose speed varies during the day, with a disk faster than a laptop's. Compare the four with one another, not with your own watch.

## How it was done

- **Machine**: 4 virtual processors of an Intel Xeon at 2.3 GHz, 16 GB of memory of which the engines could use 13, Linux 6.18, Python 3.13. Nothing else ran.
- **Licences**: may one publish such a comparison? yes. None of the three licence files says a word about benchmarks; each allows any use and publication.
  - DuckDB, MIT licence: publishing a benchmark is allowed.
  - Polars, MIT licence: publishing a benchmark is allowed.
  - DataFusion, Apache licence 2.0: publishing a benchmark is allowed.
- **The same work**: the same rows from the same files, the same types of columns, the same questions, the same number of cores. BIcraft is asked in DAX, the language of Power BI, the three others in SQL.
- **SQL written for each engine**: every question has several texts, as somebody who knows the engine would write them. All are tried on each engine, and **the fastest right one counts, for each engine separately**. For a click, the others may also
  put the rows of the click in a table first, and Polars may take the eight visuals at once: whatever is fastest counts. The texts are in [results/questions.md](results/questions.md) and [run/scripts/reports/](run/scripts/reports).
  If you know a better one, tell us: that is how this page gets better.
- **Settings**, those each one's documentation gives for this use: DuckDB in memory with compression; Polars' lazy SQL; DataFusion's cached tables, filters pushed into Parquet. Texts of few values are `ENUM`, `Categorical` and dictionaries.
- **Times**: the engines take turns and the order changes; the middle one of the tries is kept. The start of a program is in nobody's time. BIcraft forgets its kept answers before every try. Where the four do not fit in memory together, they go one after the other.
- **Opening**: the file is put out of the system's memory first, which is checked. BIcraft opens a `.pbix`, DuckDB its own file or Parquet, whichever is faster, the two others Parquet.
- **Answers** are compared cell by cell. On the three reports, all four agree everywhere. Of the 829 questions, two have no common answer, and count for nobody ([how we checked](results/checks.md)):
  - a sum of small amounts, each rounded to four decimals. Many fall exactly on a half, and up or down depends on the last digit a computer keeps. For the same group BIcraft says 422.1818, DataFusion 422.1816, DuckDB 422.1748 and Polars 422.1549; the
    exact products give 422.1785. Nobody is exact, BIcraft included.
  - a ranking of 72 months. BIcraft has two months equal, at 372.5, and gives them the same rank; the three others have one of them at 372.4999999999999, one rank lower.
- **No question was left out** because we lose it, nor because it is hard to picture: those stand in a part of their own.

## Run it again

On Linux with 4 processors, 16 GB of memory and 45 GB of free disk; Rust, Python 3.11 or newer with `venv`, a C compiler, `curl` and `git`. From the sources of BIcraft, with this folder in them:

```sh
python3 run/run.py --work ~/bicraft-bench
```

It builds BIcraft, installs the three others at the versions of [run/scripts/requirements.txt](run/scripts/requirements.txt), draws a seed, makes the data, downloads the real sets, asks the four engines, uses the three reports, and writes `report/tables.md` and
`report/questions.md` in the folder you named.

- `--quick` tries it all on 100,000 rows and the smallest real set.
- `--rows 10000000 --seed 935102` asks the questions of this page again, over the same rows: two hours and a quarter here. Then `--rows 1000000 --threads 1`, in the same folder, for one core: two hours.
- `--before BICRAFT-CLI` sets an earlier `bicraft-cli` beside this one, by turns over the same rows, in `report/since.md`; it is compared with no other engine.
- Stopped, it goes on where it was. Its other options are at the top of [run/run.py](run/run.py).

| File | What it does |
|---|---|
| [run/run.py](run/run.py) | the one command |
| [run/scripts/whole_report.py](run/scripts/whole_report.py), [run/scripts/reports/](run/scripts/reports) | the three reports, their visuals and their clicks |
| [run/report.py](run/report.py) | the tables, from the results |
| [run/since.py](run/since.py), [run/scripts/two_versions.py](run/scripts/two_versions.py) | two versions of BIcraft by turns, and their table |
| [run/scripts/](run/scripts) | how the three other engines are opened, loaded and asked; the real sets and their questions |
| `xtask/src/open_bench*`, `xtask/src/engine_unseen*` in the sources of BIcraft | the data and questions drawn from the seed, their SQL, the turns, the comparison of answers |

## The real data

None of it is copied here: the program downloads it from its owners and compares it with [the checksums](run/scripts/real/checksums.json) of the files measured. NOAA rewrites its files, so a later download may say it differs.

| Set | What | Rows | From | Licence |
|---|---|---:|---|---|
| `weather` | daily readings of the world's weather stations, 1948 and 1949: Global Historical Climatology Network daily, NOAA | 45 million | `s3.amazonaws.com/noaa-ghcn-pds` | CC0 1.0; NOAA asks to be credited |
| `scenes` | the register of the Landsat satellites' scenes, 1972 to 2021, U.S. Geological Survey | 9.6 million | `storage.googleapis.com/gcp-public-data-landsat` | public domain |
| `flights` | flights from New York in 2013, the Python package `nycflights13` 0.0.3 | 0.3 million | `pypi.org` | CC0 |

DuckDB, Polars and DataFusion are the names of their own projects, which had no part in this page.
