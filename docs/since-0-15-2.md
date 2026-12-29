# From 0.15.2 to 0.16.0, as you use it

What changes for someone who opens BIcraft every day: how long one waits, how much memory it takes, which figures are
others, and what happens to files when going back. Every time here is BIcraft's own, in seconds, on synthetic files of
our own.

**In short** (measured on 2026-12-28 on the development version of 0.16.0)

- A session of eighteen gestures on files of 10 million rows takes a fifth less waiting: 147 s instead of 185 for the three files
  together. On 1 million rows, 20 s instead of 27.
- A report opened again shows its page almost at once, up to a million rows and on some larger files; it took 0.5 to 1.7 s.
- Your files open in both versions, both ways, with the same figures.
- Four gestures of the 162 are slower by more than a tenth and 0.05 s; [they are named below](#what-is-slower).

## What was tried

Three files, each of 100,000, 1 million and 10 million rows, all saved by 0.15.2:

- **Sales**: amounts by day, product, store and customer, with a calendar and last year beside this year;
- **Readings**: measures of 500 sensors, to the second, whose numbers are nearly all different;
- **Tickets**: one wide table without any other: numbers, names, towns, a long text of its own on each row.

Each has a page of cards, charts, a table and a slicer, a page of a matrix and others, and a page with a table of the rows
themselves. The two versions took turns, three times each, on Linux with 4 cores and 16 GB; the middle time is given. The first
opening reads the file from the disk. A wait ends when every visual of the report has its values, not those of the page alone: the
page in view is there sooner.

## Ten million rows

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 2.0 | 2.3 | 3.0 | 1.5 | 1.2 | 1.1 |
| Open it again: its page is shown | 2.1 | 0.06 | 2.9 | 1.3 | 1.4 | 1.2 |
| Open it again: every figure up to date | 2.1 | 2.2 | 2.9 | 1.3 | 1.4 | 1.2 |
| Go to the next page | at once | at once | 3.6 | 3.5 | 13 | 8.9 |
| Click a slicer | 0.16 | 0.06 | 0.06 | 0.04 | 0.39 | 0.68 |
| Go to a long table | at once | at once | at once | at once | at once | at once |
| Scroll it the first time | 1.2 | 0.91 | 2.5 | 1.5 | 3.4 | 2.4 |
| Scroll on | at once | at once | at once | at once | at once | at once |
| Jump to its middle | 3.4 | 2.2 | 4.4 | 3.8 | 6.1 | 3.3 |
| Export a table by product, sensor or town | 0.10 | at once | 3.7 | 3.6 | 13 | 9.4 |
| Export the first 30,000 rows of the long table | 1.1 | 0.92 | 1.2 | 1.3 | 3.2 | 2.0 |
| Change a measure | 2.5 | 1.1 | 3.2 | 2.8 | 2.6 | 1.5 |
| Save | 1.3 | 1.2 | 1.9 | 1.7 | 1.6 | 1.9 |
| Refresh | 2.5 | 2.2 | 8.8 | 6.1 | 24 | 19 |
| Change a query | 5.2 | 6.6 | 8.4 | 9.1 | 11 | 11 |
| Save the new rows | 4.0 | 3.3 | 7.9 | 6.9 | 12 | 11 |

## One million rows

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 0.49 | 0.31 | 0.78 | 0.55 | 1.6 | 1.2 |
| Open it again: its page is shown | 0.48 | 0.04 | 0.83 | 0.05 | 1.6 | 0.05 |
| Open it again: every figure up to date | 0.48 | 0.29 | 0.83 | 0.49 | 1.6 | 1.2 |
| Go to the next page | at once | at once | at once | at once | at once | at once |
| Click a slicer | 0.09 | at once | at once | at once | 0.06 | 0.08 |
| Go to a long table | at once | at once | at once | at once | at once | at once |
| Scroll it the first time | 0.11 | 0.11 | 0.41 | 0.15 | 0.52 | 0.18 |
| Scroll on | at once | at once | at once | at once | at once | at once |
| Jump to its middle | at once | at once | at once | at once | at once | at once |
| Export a table by product, sensor or town | 0.09 | at once | at once | at once | 0.03 | 0.07 |
| Export the first 30,000 rows of the long table | 0.77 | 0.78 | 0.15 | 0.42 | 0.95 | 0.56 |
| Change a measure | 0.36 | 0.30 | 0.46 | 0.25 | 0.83 | 0.42 |
| Save | 0.53 | 0.50 | 0.87 | 0.66 | 1.8 | 1.3 |
| Refresh | 0.67 | 0.64 | 1.3 | 1.0 | 2.8 | 2.1 |
| Change a query | 0.71 | 0.69 | 1.1 | 0.76 | 1.6 | 1.4 |
| Save the new rows | 0.78 | 0.72 | 1.5 | 1.1 | 2.3 | 1.9 |

With 100,000 rows no gesture takes more than 0.4 s in either version, and no one waits longer than before.

## What is slower

| What you do | 0.15.2 | 0.16.0 | Why |
|---|--:|--:|---|
| Open the sales file, 10 million rows | 2.0 | 2.3 | the first rows of the table of rows, on another page, are chosen among all of them; the page in view has its values before |
| Change a query of the sales file, 10 million rows | 5.2 | 6.6 | the same; three runs, 4.9 to 6.6 |
| Click a slicer of the tickets file, 10 million rows | 0.39 | 0.68 | an average of the days between two dates, town by town |
| Export the rows of the readings, 1 million rows | 0.15 | 0.42 | every row is made to say how many there are, which the export did not tell before |

Saving the tickets file (1.9 instead of 1.6 above) varies from run to run: over six runs of each, the middle time is 1.9 s instead of 2.4.

## Memory

The most a whole session takes, in GB, on 10 million rows: sales 2.5 instead of 2.2, readings 4.8 instead of 5.6, tickets 4.7 instead
of 5.4. Between two gestures 0.16.0 holds more, mostly 0.3 to 0.9 GB on files of this size: it keeps what it has read so as not to read it again.

| What you do | Sales, 0.15.2 | 0.16.0 | Readings, 0.15.2 | 0.16.0 | Tickets, 0.15.2 | 0.16.0 |
|---|--:|--:|--:|--:|--:|--:|
| Open a file for the first time | 1.0 | 1.1 | 0.9 | 1.0 | 0.3 | 0.9 |
| Open it again: every figure up to date | 1.0 | 1.1 | 0.9 | 1.0 | 0.3 | 0.9 |
| Go to the next page | 0.5 | 0.8 | 2.7 | 2.8 | 2.0 | 1.4 |
| Click a slicer | 0.5 | 0.9 | 2.4 | 2.3 | 1.0 | 1.5 |
| Go to a long table | 0.5 | 0.9 | 2.0 | 2.5 | 1.0 | 1.4 |
| Scroll it the first time | 1.1 | 1.5 | 3.2 | 3.3 | 1.5 | 2.9 |
| Scroll on | 0.6 | 0.9 | 2.0 | 2.7 | 1.1 | 1.8 |
| Jump to its middle | 1.1 | 1.5 | 2.6 | 3.6 | 1.6 | 3.3 |
| Export a table by product, sensor or town | 0.5 | 0.8 | 2.7 | 2.8 | 2.0 | 1.4 |
| Export the first 30,000 rows of the long table | 1.0 | 1.4 | 2.5 | 3.0 | 1.5 | 2.3 |
| Change a measure | 0.5 | 1.0 | 2.9 | 2.9 | 1.2 | 1.7 |
| Save | 0.4 | 1.0 | 2.4 | 3.0 | 1.7 | 2.3 |
| Refresh | 0.6 | 1.1 | 5.6 | 4.2 | 5.4 | 4.3 |
| Change a query | 2.2 | 2.3 | 3.5 | 3.9 | 4.5 | 4.7 |
| Save the new rows | 2.1 | 2.5 | 5.4 | 4.8 | 4.8 | 4.6 |

## Figures that are others

Some 4,800 questions of DAX over 28 models, and 11,356 calls of single functions, were asked of both versions. The figures are the same but for these, each a correction told in the
[changelog](../CHANGELOG.md) and settled by Power BI Desktop or by Microsoft's published pages:

- `CALCULATE(…, ALLSELECTED())` within `SUMMARIZE`, `LOOKUPVALUE` and `ALLCROSSFILTERED` across relationships that filter both ways, a filter on
  pairs across a many-to-many relationship, `WINDOW` within an iterator;
- **now an error, as in Power BI**: last year (`SAMEPERIODLASTYEAR`, `DATEADD`) over days that do not follow each other, such as a chart by month without the year;
  `RANK`, `ROWNUMBER`, `INDEX` whose `MATCHBY` does not tell the rows apart. Add the year to the chart, or a column that tells the rows apart;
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
- `.pbix` files saved by 0.16.0 are 0 to 7 % larger.

## What no longer works

No command, option or parameter of 0.15.2 is gone; two commands are new. One field of an answer changed: `file.save` with nothing to
save leaves the file as it is and answers `"unchanged": true` and no `backup`, where it wrote the file and a copy.

## What was not tried

Windows and macOS (the window and the browser app are compared gesture by gesture in [ui-perf.md](ui-perf.md#the-window-by-gesture-0152-and-0160-2026-12-29)), data read live from a
database, the server with several readers, and files from Power BI Desktop.
