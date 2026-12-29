# From 0.15.2 to 0.16.0, as you use it

What changes for someone who opens BIcraft every day: how long one waits, how much memory it takes, which figures are
others, and what happens to files when going back. Every time here is BIcraft's own, in seconds, on synthetic files of
our own.

**In short** (measured on 2026-12-29 on the development version of 0.16.0)

- A session of seventeen gestures on files of 10 million rows takes half the waiting: 114 s instead of 224 for the four files together. On 1 million rows, 17 s instead of 31.
- A report opened again shows its page almost at once, up to a million rows and on some larger files.
- Your files open in both versions, both ways, with the same figures.
- One gesture of the 136 is slower by more than a tenth and 0.05 s; [it is named below](#what-is-slower).

## What was tried

Four files, each of 1 million and 10 million rows, all saved by 0.15.2:

- **Sales**: amounts by day, product, store and customer, with a calendar and last year beside this year;
- **Readings**: measures of 500 sensors, to the second, whose numbers are nearly all different;
- **Tickets**: one wide table without any other: numbers, names, towns, a long text of its own on each row;
- **Drawn**: a model whose tables, sizes, measures and visuals a program drew once the version was built.

Each has a page of cards, charts, a table and a slicer, a page of a matrix and others, and a page with a table of the rows
themselves. The two versions took turns, three times each, on Linux with 4 cores and 16 GB; the middle time is given. The first
opening reads the file from the disk. A wait ends when every visual of the report has its values, not those of the page alone: the
page in view is there sooner. "At once" is under 0.025 s. To change a query is to read a column as another type.

The page of a report opened again was timed on 2026-12-28, on three other files: 0.04 to 0.06 s with up to a million rows, for 0.5 to 1.7 before.

## Ten million rows

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 1.4 | 0.38 | 7.3 | 2.9 | 16 | 7.8 | 2.3 | 1.0 |
| Open it again: every figure up to date | 1.4 | 0.34 | 7.0 | 2.3 | 16 | 7.5 | 2.2 | 1.0 |
| Go to the next page | at once | at once | at once | at once | at once | at once | at once | at once |
| Go back | at once | at once | at once | at once | at once | at once | at once | at once |
| Click a slicer | 0.03 | 0.03 | 0.45 | 0.04 | 0.51 | 0.41 | 0.57 | 0.48 |
| Click it again | at once | at once | at once | at once | 0.28 | 0.28 | 0.31 | 0.31 |
| Go to a long table | at once | at once | at once | at once | at once | at once | at once | at once |
| Scroll it the first time | 0.95 | 0.65 | 2.0 | 0.92 | 4.2 | 1.6 | 1.4 | 0.63 |
| Scroll on | at once | at once | at once | at once | at once | at once | at once | at once |
| Jump to its middle | 1.6 | 0.46 | 3.6 | 0.49 | 3.5 | 0.46 | 3.5 | 0.49 |
| Export a table by product, sensor or town | at once | at once | 0.09 | at once | at once | at once | at once | at once |
| Export the first 30,000 rows of the long table | 0.58 | 0.07 | 1.0 | 0.07 | 2.9 | 0.23 | 0.47 | 0.11 |
| Change a measure | 1.3 | 0.13 | 3.0 | 0.40 | 4.5 | 1.2 | 1.9 | 0.78 |
| Save | 1.5 | 0.61 | 5.2 | 2.5 | 12 | 8.8 | 1.5 | 1.3 |
| Refresh | 3.2 | 1.5 | 12 | 7.8 | 28 | 17 | 4.1 | 2.9 |
| Change a query | 2.3 | 0.68 | 6.6 | 2.6 | 14 | 7.1 | 3.2 | 1.8 |
| Save the new rows | 2.7 | 1.4 | 8.5 | 6.0 | 25 | 16 | 3.1 | 2.7 |

## One million rows

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 0.35 | 0.11 | 0.91 | 0.38 | 1.4 | 0.89 | 0.74 | 0.23 |
| Open it again: every figure up to date | 0.34 | 0.10 | 0.89 | 0.30 | 1.4 | 0.86 | 0.67 | 0.22 |
| Go to the next page | at once | at once | at once | at once | at once | at once | at once | at once |
| Go back | at once | at once | at once | at once | at once | at once | at once | at once |
| Click a slicer | at once | at once | 0.04 | at once | 0.07 | 0.05 | 0.07 | 0.06 |
| Click it again | at once | at once | at once | at once | 0.03 | 0.04 | 0.04 | 0.04 |
| Go to a long table | at once | at once | at once | at once | at once | at once | at once | at once |
| Scroll it the first time | 0.11 | 0.19 | 0.47 | 0.23 | 0.27 | 0.20 | 0.49 | 0.21 |
| Scroll on | at once | at once | at once | at once | at once | at once | at once | at once |
| Jump to its middle | at once | at once | at once | at once | at once | at once | at once | at once |
| Export a table by product, sensor or town | at once | at once | at once | at once | at once | at once | at once | at once |
| Export the first 30,000 rows of the long table | 0.69 | 0.06 | 0.22 | 0.06 | 0.49 | 0.13 | 0.23 | 0.09 |
| Change a measure | 0.37 | 0.06 | 0.61 | 0.09 | 0.37 | 0.15 | 0.54 | 0.12 |
| Save | 0.52 | 0.18 | 1.1 | 0.44 | 1.2 | 1.1 | 0.74 | 0.31 |
| Refresh | 0.67 | 0.34 | 1.4 | 0.82 | 2.7 | 1.9 | 1.1 | 0.56 |
| Change a query | 0.56 | 0.48 | 0.96 | 0.58 | 1.6 | 0.86 | 0.70 | 0.52 |
| Save the new rows | 0.68 | 0.29 | 1.4 | 0.89 | 2.6 | 1.9 | 1.2 | 0.52 |

With 100,000 rows (three files, 2026-12-28) no gesture takes more than 0.4 s in either version, and no one waits longer than before.

## What is slower

| What you do | 0.15.2 | 0.16.0 | Why |
|---|--:|--:|---|
| Scroll the long table of the sales the first time, 1 million rows | 0.11 | 0.19 | the opening makes the first rows of the table alone, and no longer all of them: the first scroll does. The opening takes 0.24 s less, and each change of a measure 0.31 |

## Import a table

A table of 1 million rows added to a new model, until a question over it is answered; the middle of three times, in seconds.

| From | Sales, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|
| A CSV file (30 and 128 MB) | 0.11 | 0.05 | 0.39 | 0.14 |
| A Parquet file (6 and 38 MB) | 0.07 | 0.02 | 0.31 | 0.07 |
| A folder of twelve CSV files | 0.55 | 0.53 | 1.6 | 1.5 |

## Memory

The most a whole session takes, in GB, on 10 million rows: sales 0.9 instead of 1.1, readings 4.9 instead of 4.6, tickets 4.3 instead of 6.4, drawn 1.1 instead of 1.3.

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 0.8 | 0.3 | 2.3 | 1.6 | 2.1 | 2.0 | 0.8 | 0.5 |
| Open it again: every figure up to date | 0.8 | 0.3 | 2.3 | 1.5 | 2.1 | 2.0 | 0.8 | 0.5 |
| Go to the next page | 0.4 | 0.3 | 2.1 | 1.3 | 1.1 | 1.8 | 0.5 | 0.5 |
| Go back | 0.4 | 0.3 | 2.1 | 1.3 | 1.1 | 1.8 | 0.5 | 0.5 |
| Click a slicer | 0.4 | 0.3 | 2.5 | 1.3 | 1.1 | 1.9 | 0.5 | 0.6 |
| Click it again | 0.4 | 0.3 | 2.3 | 1.3 | 1.1 | 2.1 | 0.5 | 0.6 |
| Go to a long table | 0.4 | 0.3 | 2.4 | 1.3 | 1.1 | 2.1 | 0.5 | 0.6 |
| Scroll it the first time | 0.8 | 0.9 | 2.5 | 1.9 | 1.7 | 2.8 | 0.8 | 1.0 |
| Scroll on | 0.6 | 0.5 | 2.0 | 1.6 | 1.3 | 2.7 | 0.7 | 0.8 |
| Jump to its middle | 0.8 | 0.8 | 2.7 | 1.8 | 1.7 | 3.1 | 0.9 | 1.0 |
| Export a table by product, sensor or town | 0.6 | 0.7 | 2.3 | 1.7 | 1.5 | 3.0 | 0.8 | 0.9 |
| Export the first 30,000 rows of the long table | 0.8 | 0.7 | 2.7 | 1.7 | 1.8 | 3.2 | 0.8 | 0.9 |
| Change a measure | 0.9 | 0.7 | 2.4 | 1.7 | 1.7 | 3.2 | 1.0 | 0.9 |
| Save | 0.9 | 0.6 | 3.0 | 3.1 | 2.6 | 4.3 | 0.9 | 0.7 |
| Refresh | 0.9 | 0.9 | 4.6 | 4.4 | 6.4 | 2.7 | 1.1 | 1.0 |
| Change a query | 1.1 | 0.6 | 3.5 | 3.3 | 5.0 | 4.1 | 1.2 | 0.8 |
| Save the new rows | 1.1 | 0.8 | 4.3 | 4.9 | 6.2 | 3.6 | 1.3 | 1.1 |

## Figures that are others

Some 4,800 questions of DAX over 28 models, and 11,356 calls of single functions, were asked of both versions. The figures are the same but for these, each a correction told in the
[changelog](../CHANGELOG.md) and settled by Power BI Desktop or by Microsoft's published pages:

- `CALCULATE(…, ALLSELECTED())` within `SUMMARIZE`, `LOOKUPVALUE` and `ALLCROSSFILTERED` across relationships that filter both ways, a filter on
  pairs across a many-to-many relationship, `WINDOW` within an iterator;
- **now an error, as in Power BI**: last year (`SAMEPERIODLASTYEAR`, `DATEADD`) over days that do not follow each other, such as a chart by month without the year;
  `RANK` whose `MATCHBY` does not tell the rows apart (0.15.2 already refused it in `ROWNUMBER` and `INDEX`). Add the year to the chart, or a column that tells the rows apart;
- **answered now**: a query that redefines a measure other measures read, `NAMEOF` with `TABLE`, and fifteen long questions that 0.15.2 stopped at
  their time limit of 60 s;
- the last digit, the sixteenth, of some sums and averages; the type of an average of amounts is an amount.

## Going back to 0.15.2

A `.pbix`, a project (both formats), a template and a `model.bim` written by either version were opened, changed, saved and refreshed by the
other: the same figures, the same report, no error. Both read the same settings folder. Four things to know:

- **What you asked not to keep on this computer is kept again.** 0.15.2 does not know the setting of *Kept on this computer*, nor its size. Set
  `BICRAFT_AGG_CACHE=off` and `BICRAFT_TABLE_CACHE=off` for it.
- The Power Query editor's View switches go back to what they were by default.
- The tables a project loaded are read from their sources once more, in either direction; nothing is lost.
- `.pbix` files saved by 0.16.0 are up to 8 % larger (0 to 7 % for the files above).

## What no longer works

No command, option or parameter of 0.15.2 is gone; two commands are new. One field of an answer changed: `file.save` with nothing to
save leaves the file as it is and answers `"unchanged": true` and no `backup`, where it wrote the file and a copy.

## What was not tried

Windows and macOS (the window and the browser app are compared gesture by gesture in [ui-perf.md](ui-perf.md#the-window-by-gesture-0152-and-0160-2026-12-29)), data read live from a
database, and files from Power BI Desktop. The server with several readers has [its own tables](web-deployment.md#many-readers).
