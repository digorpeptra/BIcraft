# From 0.15.2 to 0.16.0, as you use it

What changes for someone who opens BIcraft every day: how long one waits, how much memory it takes, which figures are
others, and what happens to files when going back. Every time here is BIcraft's own, in seconds, on synthetic files of
our own.

**In short** (measured on 2026-12-29 on the code of 0.16.0)

- A session of seventeen gestures on files of 10 million rows waits 185 s instead of 366 for the four files together, half as long.
- **On files of 1 million rows it waits longer: 52 s instead of 44.** Three files are quicker, 21 s instead of 38. On the fourth, a changed measure asks for a table too large to show: both versions refuse it, 0.15.2 at once, 0.16.0 [after 5 s, at every change](#a-table-too-large-is-refused-later).
  With a change that leaves the table small enough, the four files take 27 s instead of 47.
- No visual that 0.15.2 shows is refused, on any file, after any gesture.
- A report opened again shows its page almost at once: 0.05 to 0.07 s with a million rows.
- Your files open in both versions, both ways, with the same figures.
- Twelve gestures of the 136 are slower by more than a tenth and 0.05 s, [named below](#what-is-slower): ten for that one table, two for the first scroll of a long table.

## What was tried

Four files, each of 1 million and 10 million rows, all saved by 0.15.2. They were made for this measure, so its times do not compare with those of other files:

- **Sales**: amounts by day, product, store and customer, with a calendar, last year beside this year, the year to date and shares of the total;
- **Readings**: measures of 500 sensors, to the second, whose numbers are nearly all different;
- **Tickets**: one wide table without any other: numbers, names, towns, a long text of its own on each row;
- **Drawn**: a model whose number of days and places, measures and visuals a program drew (seed 402312).

Each has a page of cards, charts, a table and a slicer, a page of a matrix and others, and a page with a table of the rows
themselves. The two versions took turns, three times each, on Linux with 4 cores and 16 GB; the middle time is given. Each opening
reads the file from the disk. A wait ends when every visual of the report has its answer, or says why it has none, not those of the page alone: the
page in view is there sooner. "At once" is under 0.025 s. To jump to the middle is to go to row 500,000: a table shows its first million rows. To change a measure is to
turn a sum into one made row by row, or to add 1 to an average; to change a query is to read a column as another type.

The page of a report opened again was timed apart. On the four files of 1 million rows with the file still in memory: 0.05 to 0.07 s, for 0.46 to 2.3 before; 0.13 to 0.17 s when the file is read from the disk, for 0.54 to 2.4.
On those of 10 million rows, once each, the file in memory: 0.06 to 0.08 s, for 2.2 to 18.

## Ten million rows

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 1.9 | 0.57 | 8.7 | 3.1 | 19 | 4.3 | 4.7 | 1.2 |
| Open it again: every figure up to date | 1.8 | 0.52 | 9.0 | 3.0 | 18 | 4.3 | 4.5 | 1.0 |
| Go to the next page | at once | at once | at once | at once | at once | at once | at once | at once |
| Go back | at once | at once | at once | at once | at once | at once | at once | at once |
| Click a slicer | 0.09 | 0.08 | 0.04 | 0.06 | 0.43 | 0.40 | 0.08 | 0.05 |
| Click it again | at once | at once | at once | at once | 0.32 | 0.33 | at once | at once |
| Go to a long table | at once | at once | at once | at once | at once | at once | at once | at once |
| Scroll it the first time | 1.6 | 0.87 | 3.8 | 0.60 | 6.5 | 1.5 | 1.9 | 1.4 |
| Scroll on | at once | at once | at once | at once | at once | at once | at once | at once |
| Jump to its middle | 4.1 | 0.55 | 4.9 | 0.80 | 4.7 | 1.4 | 4.4 | 1.1 |
| Export a table by product, sensor or town | at once | at once | at once | at once | at once | at once | at once | at once |
| Export the first 30,000 rows of the long table | 0.78 | 0.15 | 1.8 | 0.25 | 4.3 | 0.41 | 1.2 | 0.20 |
| Change a measure | 8.9 | 0.97 | 2.2 | 10 | 5.3 | 1.9 | 4.3 | 1.5 |
| Save | 9.3 | 1.8 | 6.2 | 13 | 21 | 7.4 | 7.7 | 3.1 |
| Refresh | 11 | 3.0 | 13 | 18 | 40 | 21 | 12 | 5.7 |
| Change a query | 9.1 | 2.1 | 6.1 | 10 | 20 | 5.2 | 8.1 | 3.0 |
| Save the new rows | 11 | 3.0 | 11 | 18 | 39 | 22 | 12 | 5.8 |

In all: Sales 14 s instead of 60, Readings 78 instead of 67, Tickets 70 instead of 178, Drawn 24 instead of 61.

A wait that ends with a refusal is not one that ends with figures. From the changed measure on, 0.15.2 refuses a chart of Sales, the year to date by day, after some seconds; 0.16.0 shows it. On Readings both versions refuse [the long table](#a-table-too-large-is-refused-later).

## One million rows

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 0.50 | 0.32 | 1.0 | 0.56 | 2.1 | 0.75 | 0.65 | 0.36 |
| Open it again: every figure up to date | 0.50 | 0.35 | 1.1 | 0.53 | 2.0 | 0.67 | 0.70 | 0.35 |
| Go to the next page | at once | at once | at once | at once | at once | at once | at once | at once |
| Go back | at once | at once | at once | at once | at once | at once | at once | at once |
| Click a slicer | 0.03 | 0.04 | at once | at once | 0.06 | 0.06 | 0.03 | 0.03 |
| Click it again | at once | at once | at once | at once | 0.05 | 0.04 | at once | at once |
| Go to a long table | at once | at once | at once | at once | at once | at once | at once | at once |
| Scroll it the first time | 0.10 | 0.17 | 0.42 | 0.27 | 0.75 | 0.72 | 0.12 | 0.28 |
| Scroll on | at once | at once | at once | at once | at once | at once | at once | at once |
| Jump to its middle | at once | at once | at once | at once | at once | at once | at once | at once |
| Export a table by product, sensor or town | at once | at once | at once | at once | at once | at once | at once | at once |
| Export the first 30,000 rows of the long table | 1.1 | 0.12 | 0.18 | 0.07 | 1.0 | 0.23 | 1.1 | 0.09 |
| Change a measure | 1.5 | 0.42 | 0.09 | 4.8 | 0.49 | 0.47 | 0.68 | 0.43 |
| Save | 1.8 | 0.66 | 0.57 | 5.5 | 2.3 | 1.7 | 1.1 | 0.67 |
| Refresh | 2.1 | 0.96 | 1.3 | 6.2 | 3.5 | 2.8 | 1.5 | 1.0 |
| Change a query | 1.5 | 0.59 | 0.46 | 5.3 | 1.8 | 1.0 | 1.0 | 0.61 |
| Save the new rows | 2.1 | 0.88 | 1.2 | 7.9 | 3.8 | 2.7 | 1.6 | 0.94 |

In all: Sales 4.6 s instead of 11, Readings 31 instead of 6.4, Tickets 11 instead of 18, Drawn 4.9 instead of 8.7. The refusals are those of 10 million rows.

## What is slower

| What you do | 0.15.2 | 0.16.0 | Why |
|---|--:|--:|---|
| Change a measure, Readings, 10 million rows | 2.2 | 10 | a table too large, refused later (below) |
| Save after it | 6.2 | 13 | the same |
| Refresh | 13 | 18 | the same |
| Change a query | 6.1 | 10 | the same |
| Save the new rows | 11 | 18 | the same |
| Change a measure, Readings, 1 million rows | 0.09 | 4.8 | the same |
| Save after it | 0.57 | 5.5 | the same |
| Refresh | 1.3 | 6.2 | the same |
| Change a query | 0.46 | 5.3 | the same |
| Save the new rows | 1.2 | 7.9 | the same |
| Scroll the long table the first time, Drawn, 1 million rows | 0.12 | 0.28 | the opening makes the first rows of the table alone, and no longer all of them: the first scroll does. The opening takes 0.29 s less |
| Scroll the long table the first time, Sales, 1 million rows | 0.10 | 0.17 | the same: the opening takes 0.18 s less |

### A table too large is refused later

Add a constant to an average, `AVERAGE(Readings[Temperature]) + 1`, and it has a value even where there is no reading. A table by moment, sensor and pressure then has a row for every sensor at every moment: millions of rows, which neither version shows.
0.15.2 says so at once, 0.16.0 after 5 s on 1 million rows and 4 to 8 s later than 0.15.2 on 10 million, and again after each change of the report's model, each save and each refresh. Changing page or slicer does not wait.

**What to do**: put the constant inside, `AVERAGEX(Readings, Readings[Temperature] + 1)`. Both versions show the table then, and nothing is slower. The same sessions, three times by turns:

| From the changed measure on, Readings | 1 million rows, 0.15.2 | 0.16.0 | 10 million, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|
| Change a measure | 0.59 | 0.44 | 4.8 | 0.61 |
| Save | 1.2 | 0.99 | 9.4 | 4.7 |
| Refresh | 2.1 | 1.5 | 17 | 9.6 |
| Change a query | 0.93 | 0.65 | 8.7 | 3.3 |
| Save the new rows | 1.8 | 1.4 | 15 | 9.1 |
| The whole session | 9.2 | 6.6 | 83 | 35 |

### Sums made row by row beside other days

A sum or an average made row by row (`SUMX(Sales, Sales[Amount] * 1.1)`), shown for last year, for the year to date or as a running total.
Measured on three other files (sales, readings of sensors, stays in hotels) of 1 and 10 million rows, both versions in turn, three times, the middle one:

- **840 matrices**: seven sums (times a constant, a product, with `RELATED`, an average, with `IF`, a quotient, a plain sum), alone, with last year, to date, running and as a share, by one and two groups. The same figures in both versions. One
  is slower by more than a tenth and 0.05 s: the year to date of quantity times discount by range and year, 0.073 s for 0.023. 0.15.2 counts the few products there are and adds the counts; a discount being a decimal number, 0.16.0 reads the rows.
- **The gestures**, with a measure changed into a sum made row by row, on a page of six visuals and a slicer, without a long table:

| 10 million rows | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Stays, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|
| Change a measure | 1.4 | 0.24 | 0.61 | 0.19 | 0.66 | 0.55 |
| Save | 1.8 | 0.64 | 2.5 | 1.7 | 1.2 | 0.90 |
| Refresh | 2.7 | 1.5 | 6.3 | 4.6 | 1.9 | 1.6 |
| Change a query | 3.0 | 1.6 | 5.2 | 3.0 | 2.5 | 2.2 |
| Save the new rows | 3.1 | 1.5 | 7.3 | 4.5 | 2.0 | 1.7 |

On 1 million rows none is slower either.

## Charts of a distinct count or a ratio

A combo chart with a legend, a donut and a waterfall with a breakdown ask one question more for a measure that does not add up; in 0.15.2 [some of their figures are wrong](releases/0.16.0.md#figures-to-look-at-again).
A page of two of each and a slicer, with distinct counts of customers and average prices, on 10 million rows of sales, three times by turns:

| What you do | 0.15.2 | 0.16.0 |
|---|--:|--:|
| Open the file for the first time | 0.52 | 0.45 |
| Open it again: every figure up to date | 0.50 | 0.47 |
| Click a slicer | 0.08 | 0.10 |

## Import a table

A table of 1 million rows added to a new model, until a question over it is answered; the middle of three times, in seconds.

| From | Sales, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|
| A CSV file (38 and 148 MB) | 0.16 | 0.07 | 0.52 | 0.17 |
| A Parquet file (10 and 45 MB) | 0.10 | 0.03 | 0.43 | 0.08 |
| A folder of twelve CSV files | 0.80 | 0.80 | 2.0 | 1.9 |

## Memory

The most a whole session takes, in GB, on 10 million rows: sales 1.0 instead of 1.1, readings 3.3 instead of 5.9, tickets 6.0 instead of 7.3, drawn 2.8 instead of 3.3.
Some gestures take more than they did: opening Tickets 1.7 for 1.3, a long table of Sales up to 0.9 for 0.8, the first save of Drawn 2.2 for 2.0.

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 | Drawn, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 0.8 | 0.4 | 2.5 | 1.5 | 1.3 | 1.7 | 1.2 | 0.8 |
| Open it again: every figure up to date | 0.8 | 0.4 | 2.6 | 1.5 | 1.3 | 1.7 | 1.2 | 0.9 |
| Go to the next page | 0.4 | 0.4 | 2.3 | 1.3 | 1.3 | 1.4 | 0.9 | 0.9 |
| Go back | 0.4 | 0.4 | 2.0 | 1.3 | 1.3 | 1.4 | 0.9 | 0.9 |
| Click a slicer | 0.4 | 0.4 | 2.0 | 1.4 | 1.4 | 1.4 | 0.9 | 0.9 |
| Click it again | 0.4 | 0.4 | 2.0 | 1.4 | 1.5 | 1.5 | 0.9 | 0.9 |
| Go to a long table | 0.4 | 0.4 | 2.0 | 1.4 | 1.5 | 1.5 | 0.9 | 0.9 |
| Scroll it the first time | 0.8 | 0.9 | 2.6 | 1.7 | 3.4 | 2.6 | 1.2 | 1.3 |
| Scroll on | 0.5 | 0.7 | 1.8 | 1.5 | 2.4 | 1.9 | 1.2 | 1.0 |
| Jump to its middle | 0.8 | 0.9 | 2.5 | 1.9 | 3.5 | 2.7 | 1.8 | 1.3 |
| Export a table by product, sensor or town | 0.6 | 0.8 | 2.3 | 1.6 | 2.6 | 2.4 | 1.2 | 1.2 |
| Export the first 30,000 rows of the long table | 0.8 | 0.9 | 2.6 | 1.8 | 3.5 | 2.6 | 1.4 | 1.2 |
| Change a measure | 0.8 | 0.9 | 2.4 | 1.7 | 2.7 | 2.4 | 1.3 | 1.2 |
| Save | 0.9 | 1.0 | 3.0 | 2.6 | 3.9 | 3.8 | 2.0 | 2.2 |
| Refresh | 0.9 | 1.0 | 5.5 | 3.3 | 7.3 | 5.4 | 3.2 | 2.5 |
| Change a query | 1.1 | 1.0 | 3.1 | 2.3 | 5.6 | 4.3 | 2.4 | 2.0 |
| Save the new rows | 1.1 | 1.0 | 5.9 | 3.0 | 7.0 | 6.0 | 3.3 | 2.8 |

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
