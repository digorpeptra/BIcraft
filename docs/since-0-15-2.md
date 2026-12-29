# From 0.15.2 to 0.16.0, as you use it

What changes for someone who opens BIcraft every day: how long one waits, how much memory it takes, which figures are
others, and what happens to files when going back. Every time here is BIcraft's own, in seconds, on synthetic files of
our own.

**In short** (measured on 2026-12-29 on the code of 0.16.0)

- A session of seventeen gestures on files of 10 million rows waits 224 s instead of 255 for the four files together, an eighth less. On 1 million rows, 24 s instead of 31, a quarter less.
- Three files of four are quicker at 10 million rows: 17 s instead of 18, 24 instead of 45, 110 instead of 154. The fourth takes twice as long, 73 s instead of 37, because of [one table that is no longer shown](#what-is-slower).
- A report opened again shows its page almost at once: 0.05 to 0.06 s with a million rows.
- Your files open in both versions, both ways, with the same figures.
- Twelve gestures of the 136 are slower by more than a tenth and 0.05 s, and two long tables of 10 million rows are refused where 0.15.2 shows them; [they are named below](#what-is-slower).

## What was tried

Four files, each of 1 million and 10 million rows, all saved by 0.15.2. They were made for this measure, so its times do not compare with those that earlier drafts of this page gave on other files:

- **Sales**: amounts by day, product, store and customer, with a calendar, last year beside this year and shares of the total;
- **Readings**: measures of 500 sensors, to the second, whose numbers are nearly all different;
- **Tickets**: one wide table without any other: numbers, names, towns, a long text of its own on each row;
- **Drawn**: a model whose tables, sizes, measures and visuals a program drew once the version was built (seed 402312).

Each has a page of cards, charts, a table and a slicer, a page of a matrix and others, and a page with a table of the rows
themselves. The two versions took turns, three times each, on Linux with 4 cores and 16 GB; the middle time is given. Each opening
reads the file from the disk. A wait ends when every visual of the report has its answer, not those of the page alone: the
page in view is there sooner. "At once" is under 0.025 s. To jump to the middle is to go to row 500,000: a table shows its first million rows. To change a measure is to
turn a sum into one made row by row, or to add to an average; to change a query is to read a column as another type.

The page of a report opened again was timed apart, on the four files of 1 million rows with the file still in memory: 0.05 to 0.06 s, for 0.6 to 1.6 before; 0.11 to 0.13 s when the file is read from the disk.
On three of the files of 10 million rows, once each: 0.06 to 0.08 s, for 1.2 to 2.9.

## Ten million rows

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 1.5 | 0.43 | 7.6 | 2.6 | 20 | 13 | 3.8 | 1.2 |
| Open it again: every figure up to date | 1.5 | 0.48 | 7.5 | 2.6 | 19 | 13 | 3.6 | 1.2 |
| Go to the next page | at once | at once | at once | at once | at once | at once | at once | at once |
| Go back | at once | at once | at once | at once | at once | at once | at once | at once |
| Click a slicer | 0.07 | 0.05 | 0.14 | 0.08 | 0.98 | 0.55 | 0.10 | 0.09 |
| Click it again | at once | at once | at once | at once | 0.33 | 0.33 | at once | at once |
| Go to a long table | at once | at once | at once | at once | at once | at once | at once | at once |
| Scroll it the first time | 0.96 | 0.70 | 1.4 | 0.76 | 5.7 | 1.1 | 1.6 | 1.1 |
| Scroll on | at once | at once | at once | at once | at once | at once | at once | at once |
| Jump to its middle | 1.4 | 0.70 | 1.7 | 0.49 | 3.4 | 0.53 | 3.9 | 0.81 |
| Export a table by product, sensor or town | at once | at once | at once | at once | at once | at once | at once | at once |
| Export the first 30,000 rows of the long table | 0.46 | 0.10 | 0.94 | 0.21 | 0.32 | 0.31 | 0.98 | 0.14 |
| Change a measure | 1.8 | 2.5 | 0.22 | 0.26 | 4.2 | 2.7 | 1.7 | 12 |
| Save | 1.4 | 1.3 | 2.1 | 2.8 | 19 | 15 | 3.2 | 13 |
| Refresh | 3.3 | 5.2 | 12 | 6.3 | 33 | 26 | 6.5 | 16 |
| Change a query | 2.5 | 3.4 | 4.6 | 1.9 | 17 | 12 | 4.6 | 13 |
| Save the new rows | 3.2 | 2.2 | 7.7 | 6.1 | 32 | 25 | 6.7 | 15 |

A wait that ends with a refusal is not one that ends with figures. Tickets: 0.16.0 refuses the long table at the opening and after the refresh. Drawn: it refuses it from the changed measure on, and the gestures after it wait for that again. Readings: 0.15.2 refuses it from the changed measure on, where 0.16.0 shows it.

## One million rows

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 0.69 | 0.26 | 0.97 | 0.38 | 1.5 | 1.1 | 0.56 | 0.32 |
| Open it again: every figure up to date | 0.70 | 0.26 | 0.92 | 0.39 | 1.5 | 1.1 | 0.59 | 0.30 |
| Go to the next page | at once | at once | at once | at once | at once | at once | at once | at once |
| Go back | at once | at once | at once | at once | at once | at once | at once | at once |
| Click a slicer | at once | at once | at once | at once | 0.07 | 0.06 | at once | at once |
| Click it again | at once | at once | at once | at once | 0.04 | 0.03 | at once | at once |
| Go to a long table | at once | at once | at once | at once | at once | at once | at once | at once |
| Scroll it the first time | 0.40 | 0.19 | 0.50 | 0.18 | 0.31 | 0.18 | 0.13 | 0.19 |
| Scroll on | at once | at once | at once | at once | at once | at once | at once | at once |
| Jump to its middle | at once | at once | at once | at once | at once | at once | at once | at once |
| Export a table by product, sensor or town | at once | at once | at once | at once | at once | at once | at once | at once |
| Export the first 30,000 rows of the long table | 0.14 | 0.07 | 0.16 | 0.07 | 0.14 | 0.12 | 1.1 | 0.07 |
| Change a measure | 0.60 | 0.49 | 0.03 | 0.12 | 0.46 | 0.45 | 0.36 | 0.39 |
| Save | 0.85 | 0.70 | 0.53 | 0.59 | 1.4 | 1.4 | 0.78 | 0.61 |
| Refresh | 1.1 | 0.98 | 1.0 | 0.91 | 2.7 | 2.6 | 1.2 | 0.99 |
| Change a query | 0.81 | 0.71 | 0.43 | 0.41 | 1.3 | 1.1 | 0.89 | 0.61 |
| Save the new rows | 1.0 | 0.85 | 1.1 | 0.94 | 2.8 | 2.3 | 1.2 | 0.92 |

On Readings, 0.15.2 refuses the long table from the changed measure on, where 0.16.0 shows it.

With 100,000 rows (three other files, 2026-12-28, a tree before this one) no gesture took more than 0.4 s in either version, and no one waited longer than before.

## What is slower

**Two tables of 10 million rows are refused, where 0.15.2 shows their first rows:**

- a table by a date, two names and a column of the facts, with a sum made row by row, such as `SUMX(Orders, Orders[Value 1] * 1.1)`: "more than 5000000 combinations of grouping values to evaluate", after 12 s; 0.15.2 shows it in 1.7 s. Written `SUM(Orders[Value 1]) * 1.1`, it shows in 0.9 s;
- a table of the rows themselves (number, moment, town, a long text, a sum) at the opening of a large file: "the measures take longer than the preview allows", and it stays so until the measure or the data change. 0.15.2 shows it after 17 s. On a faster computer it may have the time.

| What you do | 0.15.2 | 0.16.0 | Why |
|---|--:|--:|---|
| Change a measure, Drawn, 10 million rows | 1.7 | 12 | the first of the two tables above |
| Save after it | 3.2 | 13 | the same |
| Refresh | 6.5 | 16 | the same |
| Change a query | 4.6 | 13 | the same |
| Save the new rows | 6.7 | 15 | the same |
| Change a measure, Sales, 10 million rows | 1.8 | 2.5 | a matrix of the change since last year by range and year, whose sum is now made row by row: 1.2 s for 0.4 |
| Refresh | 3.3 | 5.2 | the same matrix for a part; the rest was not looked for |
| Change a query | 2.5 | 3.4 | the same |
| Save, Readings, 10 million rows | 2.1 | 2.8 | not looked for |
| Save, Readings, 1 million rows | 0.53 | 0.59 | not looked for |
| Change a measure, Readings, 1 million rows | 0.03 | 0.12 | 0.15.2 refuses the long table, 0.16.0 makes it |
| Scroll the long table the first time, Drawn, 1 million rows | 0.13 | 0.19 | the opening makes the first rows of the table alone, and no longer all of them: the first scroll does. The opening takes 0.23 s less |

## Import a table

A table of 1 million rows added to a new model, until a question over it is answered; the middle of three times, in seconds.

| From | Sales, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|
| A CSV file (32 and 158 MB) | 0.10 | 0.05 | 0.45 | 0.14 |
| A Parquet file (7 and 32 MB) | 0.06 | 0.03 | 0.31 | 0.07 |
| A folder of twelve CSV files | 0.54 | 0.57 | 1.6 | 1.5 |

## Memory

The most a whole session takes, in GB, on 10 million rows: sales 1.2 in both, readings 4.1 instead of 5.5, tickets 4.4 instead of 6.4, drawn 2.2 instead of 2.7.

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 0.8 | 0.3 | 2.5 | 1.5 | 2.1 | 1.5 | 1.1 | 0.9 |
| Open it again: every figure up to date | 0.8 | 0.3 | 2.5 | 1.5 | 2.2 | 1.5 | 1.1 | 0.9 |
| Go to the next page | 0.6 | 0.5 | 2.2 | 1.5 | 1.2 | 1.5 | 1.2 | 1.1 |
| Go back | 0.6 | 0.5 | 2.4 | 1.6 | 1.2 | 1.6 | 1.3 | 1.2 |
| Click a slicer | 0.6 | 0.5 | 2.6 | 1.8 | 1.2 | 2.0 | 1.1 | 1.4 |
| Click it again | 0.6 | 0.5 | 2.2 | 1.7 | 1.0 | 2.2 | 1.1 | 1.3 |
| Go to a long table | 0.6 | 0.5 | 2.1 | 1.9 | 1.0 | 2.3 | 0.9 | 1.3 |
| Scroll it the first time | 0.9 | 0.9 | 2.1 | 2.6 | 1.7 | 3.3 | 1.2 | 1.5 |
| Scroll on | 0.6 | 0.6 | 1.7 | 1.7 | 1.2 | 2.7 | 0.9 | 1.3 |
| Jump to its middle | 0.8 | 0.9 | 2.2 | 1.9 | 1.7 | 2.9 | 1.2 | 1.5 |
| Export a table by product, sensor or town | 0.7 | 0.7 | 1.9 | 1.7 | 1.4 | 2.8 | 0.9 | 1.3 |
| Export the first 30,000 rows of the long table | 0.7 | 0.7 | 2.2 | 1.8 | 1.4 | 2.8 | 1.2 | 1.4 |
| Change a measure | 0.9 | 1.2 | 1.9 | 1.8 | 1.7 | 3.1 | 1.2 | 2.2 |
| Save | 0.9 | 1.2 | 2.7 | 3.2 | 2.7 | 3.3 | 1.4 | 2.0 |
| Refresh | 1.0 | 1.2 | 5.2 | 3.0 | 6.4 | 4.1 | 2.1 | 2.0 |
| Change a query | 1.1 | 1.2 | 2.5 | 3.0 | 4.5 | 4.4 | 1.9 | 2.1 |
| Save the new rows | 1.2 | 1.2 | 5.5 | 4.1 | 6.0 | 4.1 | 2.7 | 2.2 |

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
- `.pbix` files saved by 0.16.0 are up to 8 % larger (0 to 7 % for the files of an earlier comparison).

## What no longer works

No command, option or parameter of 0.15.2 is gone; two commands are new. One field of an answer changed: `file.save` with nothing to
save leaves the file as it is and answers `"unchanged": true` and no `backup`, where it wrote the file and a copy.

## What was not tried

Windows and macOS (the window and the browser app are compared gesture by gesture in [ui-perf.md](ui-perf.md#the-window-by-gesture-0152-and-0160-2026-12-29)), data read live from a
database, and files from Power BI Desktop. The server with several readers has [its own tables](web-deployment.md#many-readers).
