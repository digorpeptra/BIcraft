# How long BIcraft takes

What you wait for when you use a report, from a small file to a hundred million rows, and the memory it needs.

**Measured on 31 December 2026**, on the code of 0.16.2 while it was made (commit `1373ea7f`), on a virtual machine with
Linux, 4 processors (Intel Xeon at 2.3 GHz) and 16 GB of memory, with nothing else running. A recent laptop has more
and faster processors. Windows and macOS were not measured.

0.16.3 was measured beside 0.16.2 on 1 January 2027, on one machine, up to ten million rows: the times are the same, but for a click on a slicer at
ten million rows, which takes a third longer.

## In short

- **Up to a million rows, you do not wait**: a page, a click or a new formula shows in less than a tenth of a second.
- **With ten million rows**, the report opens in 0.2 seconds, and a click on a slicer takes 0.06.
- **With a hundred million rows**, it opens in under 3 seconds and a click takes 0.3. Loading all the data again takes 13 seconds.
- **Memory**: 0.5 GB to read ten million rows, 3.4 GB to read a hundred million.

## The report measured

A sales report of four pages: figures in large, a column chart, a bar chart, a line with last year beside this year, long tables, a
cross-table, and two slicers on each page. Behind it, one table of sales, whose size changes, and three small ones: 1,000 products, 200
stores and five years of days. One sale in ten is a new customer, so the largest report has ten million of them.

| Sales | The report's file |
|---|---:|
| 100 thousand | 2 MB |
| 1 million | 13 MB |
| 10 million | 109 MB |
| 100 million | 1.2 GB |

All the times below are in seconds. They stop when the page is ready, with the figures of all its visuals. The start of
the app itself and the time your screen takes are not in them.

## Reading a report

| You… | 100 thousand | 1 million | 10 million | 100 million |
|---|---:|---:|---:|---:|
| open the report | 0.04 | 0.07 | 0.20 | 2.7 |
| turn to a page you have not seen yet | 0.02 | 0.03 | 0.16 | 1.3 |
| click a slicer | 0.01 | 0.02 | 0.06 | 0.30 |

- **Opening** goes from the file on the disk, which the computer has not read yet, to the first page.
- **Turning a page** is the slowest of the three other pages, straight after opening. In the app, BIcraft
  prepares the other pages while you look at the first, so you often wait less.
- **Clicking a slicer** is the slowest of three clicks, each on another region.

## Changing a report

| You… | 100 thousand | 1 million | 10 million | 100 million |
|---|---:|---:|---:|---:|
| change a formula, and see the page again | 0.01 | 0.01 | 0.04 | 0.22 |
| save it | 0.06 | 0.05 | 0.23 | 2.4 |
| make a PDF of its four pages | 0.08 | 0.13 | 0.42 | 6.3 |

The formula is the one of the sales, which most visuals of the page show. The PDF is made just after that change, so the
figures of the other pages are computed again for it.

## Loading the data

| You… | 100 thousand | 1 million | 10 million | 100 million |
|---|---:|---:|---:|---:|
| make the report from its data files, and save it | 0.10 | 0.20 | 1.1 | 12 |
| refresh all its data | 0.10 | 0.20 | 1.0 | 13 |
| see the page again after the refresh | 0.03 | 0.07 | 0.15 | 2.3 |

The data are CSV files on the same computer, and a refresh reads every row again and writes the report's file. From a database or over a network, most of
the wait is usually theirs, not BIcraft's.

## The memory it takes

The most BIcraft held at any moment, in MB:

| While you… | 100 thousand | 1 million | 10 million | 100 million |
|---|---:|---:|---:|---:|
| read the report: open, turn the pages, click | 120 | 180 | 500 | 3,400 |
| change it, save it, make the PDF | 160 | 200 | 450 | 3,500 |
| refresh it | 170 | 280 | 620 | 2,700 |
| make it from its data files | 150 | 280 | 730 | 3,500 |

The app's window adds its own share, which is not counted here. BIcraft looks at the memory your computer has: with
less, it may keep less ready and take longer, or refuse and say why ([limits](limits.md)).

## How far to trust these figures

- Each is the middle one of five tries, and everything was measured twice. The second time gave the same figures within a tenth, or within 0.02 seconds for the shortest.
- One try among the five can be slower: up to half as long again, or 0.05 seconds more for the shortest.
- **It is one report.** Yours may have more visuals on a page, harder formulas or more columns. A page is as slow as its slowest visual.
- They are BIcraft's own times. How it compares with other engines, over real public data, is on [a page of its own](comparison/README.md).

## Measure it yourself

You need the source and Rust ([how to build](../CONTRIBUTING.md)). The first build takes long, some 25 minutes on the machine above; then:

```text
cargo xtask bench everyday
```

It makes the reports of 100 thousand, one million and ten million sales, does all of the above five times, and removes its files. For the
last column too, with 10 GB free on the disk and six minutes for the whole:

```text
cargo xtask bench everyday --rows 100000,1000000,10000000,100000000
```

Close everything else first: it waits until the computer is idle, and says so when it was not. On Windows and macOS the opening
is not as strict, because the report's file may still be in the computer's memory.

For the other measures, made for those who work on the code, read [the benches](dev/benches.md); for the older figures, [their record](history/benchmarks-log.md).
